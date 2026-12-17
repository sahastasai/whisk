use anyhow::{anyhow, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const KNOBS: [&str; 5] = [
    "WORKERS",
    "DENSE_NODES",
    "MEMO_SLOTS",
    "PINNED_ENTRIES",
    "STORAGE_MIB",
];
const REFERENCE: Build = Build([8, 35_000, 16_384, 16, 32]);
const REQUEST_OVERRIDES: [&str; 8] = [
    "FLUIDO_JOBS",
    "FLUIDO_STORAGE_MIB",
    "FLUIDO_PRICE_CACHE",
    "FLUIDO_LEGACY_SATURATION",
    "FLUIDO_NODE_LIMIT",
    "FLUIDO_ITER_LIMIT",
    "FLUIDO_TIME_LIMIT",
    "FLUIDO_DUMP_EGRAPH",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Build(pub [usize; 5]);

impl Build {
    pub fn command(self) -> String {
        self.variables()
            .map(|(name, value)| format!("{name}={value} "))
            .collect::<String>()
            + "cargo build --locked --release -p fluido"
    }

    fn variables(self) -> impl Iterator<Item = (String, String)> {
        KNOBS
            .into_iter()
            .zip(self.0)
            .map(|(name, value)| (format!("FLUIDO_BUILD_{name}"), value.to_string()))
    }
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Objective {
    #[default]
    Latency,
    Memory,
}

impl Objective {
    pub fn name(self) -> &'static str {
        match self {
            Self::Latency => "latency",
            Self::Memory => "peak RSS",
        }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Space {
    workers: Option<Vec<usize>>,
    dense_nodes: Option<Vec<usize>>,
    memo_slots: Option<Vec<usize>>,
    pinned_entries: Option<Vec<usize>>,
    storage_mib: Option<Vec<usize>>,
}

impl Space {
    fn builds(&self) -> Result<Vec<Build>> {
        let axes = [
            &self.workers,
            &self.dense_nodes,
            &self.memo_slots,
            &self.pinned_entries,
            &self.storage_mib,
        ];
        let bounds = [
            (1, 64),
            (0, u32::MAX as usize),
            (0, 1 << 24),
            (0, 1 << 20),
            (1, 1 << 20),
        ];
        let mut builds = vec![REFERENCE];
        for (index, values) in axes.into_iter().enumerate() {
            let mut values = values.clone().unwrap_or_else(|| vec![REFERENCE.0[index]]);
            values.sort_unstable();
            values.dedup();
            ensure!(!values.is_empty(), "{} has no values", KNOBS[index]);
            for &n in &values {
                ensure!(
                    (bounds[index].0..=bounds[index].1).contains(&n),
                    "{} is out of range: {n}",
                    KNOBS[index]
                );
                ensure!(
                    index != 2 || n == 0 || n.is_power_of_two(),
                    "memo_slots requires zero or powers of two"
                );
            }
            let mut next = Vec::new();
            let size = builds
                .len()
                .checked_mul(values.len())
                .context("build space size overflow")?;
            next.try_reserve_exact(size)
                .context("allocate build space")?;
            for build in builds {
                for &n in &values {
                    let mut candidate = build;
                    candidate.0[index] = n;
                    next.push(candidate);
                }
            }
            builds = next;
        }
        Ok(builds)
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Workload {
    name: String,
    stock: Vec<f64>,
    targets: Vec<f64>,
    #[serde(default = "one")]
    weight: f64,
    mixing_cost: Option<f64>,
    reactant_cost: Option<f64>,
    storage_cost: Option<f64>,
}

fn one() -> f64 {
    1.0
}
fn one_run() -> usize {
    1
}
fn hour() -> u64 {
    3600
}
fn address_space() -> u64 {
    2048
}
fn seed() -> u64 {
    1
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(default)]
    pub objective: Objective,
    pub memory_mib: u64,
    pub timeout_seconds: u64,
    #[serde(default = "hour")]
    reference_timeout_seconds: u64,
    #[serde(default = "address_space")]
    address_space_mib: u64,
    #[serde(default = "one_run")]
    repeats: usize,
    /// With a budget, select measured points adaptively. Without one, evaluate the whole space.
    pub trials: Option<usize>,
    #[serde(default = "seed")]
    seed: u64,
    #[serde(default)]
    space: Space,
    workloads: Vec<Workload>,
}

impl Query {
    pub fn load(path: &Path) -> Result<Self> {
        let query: Self = toml::from_str(&fs::read_to_string(path)?)?;
        ensure!(
            query.memory_mib > 0
                && query.timeout_seconds > 0
                && query.reference_timeout_seconds > 0
                && query.repeats > 0
                && query.address_space_mib > 0
                && query.trials != Some(0),
            "budgets must be positive"
        );
        ensure!(
            query.address_space_mib <= u64::MAX / (1 << 20) && query.memory_mib <= u64::MAX / 1024,
            "memory budget is too large"
        );
        ensure!(!query.workloads.is_empty(), "define at least one workload");
        for w in &query.workloads {
            ensure!(
                !w.name.trim().is_empty()
                    && w.weight.is_finite()
                    && w.weight > 0.0
                    && !w.stock.is_empty()
                    && !w.targets.is_empty(),
                "invalid workload {}",
                w.name
            );
            ensure!(
                w.stock
                    .iter()
                    .chain(&w.targets)
                    .all(|c| (0.0..=1.0).contains(c)),
                "workload {} has concentrations outside [0, 1]",
                w.name
            );
            ensure!(
                [w.mixing_cost, w.reactant_cost, w.storage_cost]
                    .into_iter()
                    .flatten()
                    .all(|c| c.is_finite() && c >= 0.0),
                "workload {} has invalid costs",
                w.name
            );
        }
        ensure!(
            query
                .workloads
                .iter()
                .map(|w| w.weight)
                .sum::<f64>()
                .is_finite(),
            "total weight overflows"
        );
        Ok(query)
    }
}

#[derive(Clone, Debug)]
pub struct Point {
    pub build: Build,
    pub seconds: f64,
    pub rss_kib: u64,
}

pub fn frontier(points: &[Point], objective: Objective) -> Vec<&Point> {
    let mut front: Vec<_> = points
        .iter()
        .filter(|p| {
            !points.iter().any(|q| {
                q.seconds <= p.seconds
                    && q.rss_kib <= p.rss_kib
                    && (q.seconds < p.seconds || q.rss_kib < p.rss_kib)
            })
        })
        .collect();
    front.sort_by(|a, b| {
        let time = a.seconds.total_cmp(&b.seconds);
        let space = a.rss_kib.cmp(&b.rss_kib);
        match objective {
            Objective::Latency => time.then(space),
            Objective::Memory => space.then(time),
        }
        .then(a.build.cmp(&b.build))
    });
    front
}

pub enum Update {
    Status(String),
    Point(Point),
    Rejected(String),
    Finished(Result<()>),
}

struct Evaluation {
    seconds: f64,
    rss_kib: u64,
    hash: [u8; 32],
}

fn cancelled(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "cancelled");
    Ok(())
}

fn terminate(child: &mut Child) {
    // Each subprocess owns a fresh process group, including rustc processes launched by Cargo.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    let _ = child.wait();
}

fn compile(build: Build, target: &Path, stop: &AtomicBool) -> Result<PathBuf> {
    cancelled(stop)?;
    let mut log = tempfile::tempfile()?;
    let mut child = Command::new("cargo")
        .args(["build", "--locked", "--release", "-p", "fluido"])
        .envs(build.variables())
        .env("CARGO_TARGET_DIR", target)
        .process_group(0)
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .spawn()?;
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            terminate(&mut child);
            return Err(anyhow!("cancelled"));
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    if !status.success() {
        let size = log.metadata()?.len();
        log.seek(SeekFrom::Start(size.saturating_sub(4096)))?;
        let mut tail = Vec::new();
        log.read_to_end(&mut tail)?;
        return Err(anyhow!("build failed: {}", String::from_utf8_lossy(&tail)));
    }
    Ok(target.join("release/fluido"))
}

fn sample(child: &Child) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{}/status", child.id())).ok()?;
    status
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn evaluate(
    binary: &Path,
    work: &Workload,
    query: &Query,
    reference: bool,
    stop: &AtomicBool,
) -> Result<Evaluation> {
    cancelled(stop)?;
    let mut log = tempfile::tempfile()?;
    let mut command = Command::new("prlimit");
    command
        .arg(format!("--as={}", query.address_space_mib << 20))
        .arg("--")
        .arg(binary)
        .args(["--time-limit", "10"]);
    for (flag, values) in [
        ("--input-space", &work.stock),
        ("--target-concentration", &work.targets),
    ] {
        for value in values {
            command.arg(flag).arg(value.to_string());
        }
    }
    for (flag, value) in [
        ("--mixing-unit-cost", work.mixing_cost),
        ("--reactant-cost", work.reactant_cost),
        ("--storage-unit-cost", work.storage_cost),
    ] {
        if let Some(value) = value {
            command.arg(flag).arg(value.to_string());
        }
    }
    for key in REQUEST_OVERRIDES {
        command.env_remove(key);
    }
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdout(log.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let mut rss = 0;
    let deadline = Duration::from_secs(if reference {
        query.reference_timeout_seconds
    } else {
        query.timeout_seconds
    });
    loop {
        rss = rss.max(sample(&child).unwrap_or(0));
        if stop.load(Ordering::Relaxed)
            || start.elapsed() >= deadline
            || (!reference && rss > query.memory_mib * 1024)
        {
            terminate(&mut child);
            cancelled(stop)?;
            ensure!(
                reference || rss <= query.memory_mib * 1024,
                "{} exceeded RSS ceiling",
                work.name
            );
            return Err(anyhow!("{} exceeded its deadline", work.name));
        }
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{} exited with {status}", work.name);
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let seconds = start.elapsed().as_secs_f64();
    ensure!(rss > 0, "{} exited before RSS could be measured", work.name);
    log.rewind()?;
    let mut sha = Sha256::new();
    std::io::copy(&mut log, &mut sha)?;
    Ok(Evaluation {
        seconds,
        rss_kib: rss,
        hash: sha.finalize().into(),
    })
}

fn reward(point: &Point, query: &Query) -> f64 {
    let time = point.seconds / query.timeout_seconds as f64;
    let rss = point.rss_kib as f64 / (1024.0 * query.memory_mib as f64);
    1.0 - match query.objective {
        Objective::Latency => time,
        Objective::Memory => rss,
    }
}

pub fn run(query: &Query, report: impl Fn(Update), stop: &AtomicBool) -> Result<()> {
    let mut builds = query.space.builds()?;
    let limit = query.trials.unwrap_or(builds.len()).min(builds.len());
    let target = fs::canonicalize(".")?
        .join(std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()))
        .join("whisk-tune-build");
    ensure!(
        Path::new("fluido/Cargo.toml").is_file(),
        "run the tuner from the Whisk workspace root"
    );
    fs::create_dir_all(&target)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(target.join("search.lock"))?;
    // Keep the lock through all builds and measurements of this campaign.
    ensure!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
        "another tuner is using {}",
        target.display()
    );
    report(Update::Status("Building the reference".into()));
    let binary = compile(REFERENCE, &target, stop)?;
    let mut reference = Vec::new();
    for work in &query.workloads {
        report(Update::Status(format!(
            "Measuring reference · {}",
            work.name
        )));
        reference.push(evaluate(&binary, work, query, true, stop)?.hash);
    }

    let mut observations: [HashMap<usize, (f64, u32)>; KNOBS.len()] =
        std::array::from_fn(|_| HashMap::new());
    let mut random = query.seed;
    for trial in 0..limit {
        cancelled(stop)?;
        random = random
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let index = if query.trials.is_none() {
            0
        } else if trial < 2 || (random >> 32) % 4 == 0 {
            ((random >> 32) as usize) % builds.len()
        } else {
            let value = |build: &Build| {
                observations
                    .iter()
                    .zip(build.0)
                    .map(|(axis, setting)| {
                        axis.get(&setting)
                            .map_or(0.5, |&(sum, count)| sum / f64::from(count))
                    })
                    .sum::<f64>()
            };
            builds
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| value(a).total_cmp(&value(b)))
                .unwrap()
                .0
        };
        let build = builds.remove(index);
        report(Update::Status(format!(
            "Building {}/{} · {:?}",
            trial + 1,
            limit,
            build.0
        )));
        let result = (|| -> Result<Point> {
            let binary = compile(build, &target, stop)?;
            let mut point = Point {
                build,
                seconds: 0.0,
                rss_kib: 0,
            };
            let weight: f64 = query.workloads.iter().map(|w| w.weight).sum();
            for (work, expected) in query.workloads.iter().zip(&reference) {
                report(Update::Status(format!(
                    "{}/{} · {}",
                    trial + 1,
                    limit,
                    work.name
                )));
                let mut times = Vec::new();
                for _ in 0..query.repeats {
                    let measured = evaluate(&binary, work, query, false, stop)?;
                    ensure!(
                        measured.hash == *expected,
                        "{} changed its CLI output",
                        work.name
                    );
                    point.rss_kib = point.rss_kib.max(measured.rss_kib);
                    times.push(measured.seconds);
                }
                times.sort_by(f64::total_cmp);
                let median = (times[times.len() / 2] + times[(times.len() - 1) / 2]) / 2.0;
                point.seconds += (work.weight / weight) * median;
            }
            Ok(point)
        })();
        let gain = match result {
            Ok(point) => {
                let gain = reward(&point, query);
                report(Update::Point(point));
                gain
            }
            Err(error) => {
                cancelled(stop)?;
                report(Update::Rejected(format!(
                    "Rejected {:?} · {error:#}",
                    build.0
                )));
                -1.0
            }
        };
        if query.trials.is_some() {
            for (axis, setting) in observations.iter_mut().zip(build.0) {
                let (sum, count) = axis.entry(setting).or_default();
                *sum += gain;
                *count += 1;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_can_trade_latency_for_memory() {
        let make = |workers, seconds, rss_kib| Point {
            build: Build([workers, 0, 0, 0, 1]),
            seconds,
            rss_kib,
        };
        let points = [make(1, 2.0, 10), make(2, 1.0, 20), make(3, 3.0, 11)];
        assert_eq!(frontier(&points, Objective::Latency)[0].build.0[0], 2);
        let memory = frontier(&points, Objective::Memory);
        assert_eq!(memory[0].build.0[0], 1);
        assert_eq!(memory.len(), 2);
    }
}
