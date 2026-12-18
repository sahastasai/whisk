mod search;

use anyhow::{bail, Result};
use clap::Parser;
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use ratatui::{
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, Paragraph, Row, Table, TableState, Wrap},
    DefaultTerminal,
};
use search::{frontier, Objective, Point, Query, Update};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

#[derive(Parser)]
#[command(about = "Select a Whisk build for a measured workload and resource budget")]
struct Args {
    /// Workload and build settings in TOML.
    #[arg(default_value = "docs/src/reproduction/tune.toml")]
    query: PathBuf,
    /// Run without the interactive terminal and print the measured frontier.
    #[arg(long)]
    batch: bool,
    /// Write a shell script with the selected build command.
    #[arg(long, default_value = "whisk-build.sh")]
    export: PathBuf,
}

fn export(path: &Path, point: &Point) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    writeln!(file, "#!/bin/sh\n{}\n", point.build.command())?;
    Ok(())
}

struct Screen {
    points: Vec<Point>,
    objective: Objective,
    selected: usize,
    status: String,
    rejected: usize,
    last_rejection: Option<String>,
}

fn tui(
    terminal: &mut DefaultTerminal,
    query: &Query,
    path: &Path,
    events: mpsc::Receiver<Update>,
) -> Result<()> {
    let mut ui = Screen {
        points: Vec::new(),
        objective: query.objective,
        selected: 0,
        status: "Preparing the reference build".into(),
        rejected: 0,
        last_rejection: None,
    };
    loop {
        while let Ok(update) = events.try_recv() {
            match update {
                Update::Status(status) => ui.status = status,
                Update::Point(point) => ui.points.push(point),
                Update::Rejected(reason) => {
                    ui.rejected += 1;
                    ui.status = reason.clone();
                    ui.last_rejection = Some(reason);
                }
                Update::Finished(result) => {
                    ui.status = match result {
                        Ok(()) if ui.points.is_empty() => ui.last_rejection.clone().map_or_else(
                            || "Complete · no feasible, verified build".into(),
                            |reason| format!("No feasible build · {reason}"),
                        ),
                        Ok(()) => "Complete · select a measured build to export".into(),
                        Err(error) => format!("Stopped · {error:#}"),
                    };
                }
            }
        }
        let front = frontier(&ui.points, ui.objective);
        ui.selected = ui.selected.min(front.len().saturating_sub(1));
        let chosen = front.get(ui.selected).copied();
        terminal.draw(|frame| {
            let panels = Layout::vertical([
                Constraint::Length(3),
                Constraint::Min(4),
                Constraint::Length(8),
                Constraint::Length(3),
            ])
            .split(frame.area());
            let title = format!(
                "RSS ≤ {} MiB  Deadline {} s per case  {}  {} feasible / {} rejected",
                query.memory_mib,
                query.timeout_seconds,
                ui.objective.name(),
                ui.points.len(),
                ui.rejected
            );
            frame.render_widget(
                Paragraph::new(title).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Whisk build explorer "),
                ),
                panels[0],
            );
            let rows = front.iter().map(|p| {
                let [workers, dense, memo, pinned, reserve, ..] = p.build.0;
                Row::new([
                    workers.to_string(),
                    dense.to_string(),
                    memo.to_string(),
                    pinned.to_string(),
                    reserve.to_string(),
                    format!("{:.3}", p.seconds),
                    format!("{:.2}", p.rss_kib as f64 / 1024.0),
                ])
            });
            let table = Table::new(rows, [8, 11, 10, 9, 11, 12, 11].map(Constraint::Length))
                .header(
                    Row::new([
                        "Workers",
                        "Dense nodes",
                        "Memo slots",
                        "Pinned",
                        "Reserve MiB",
                        "Latency s",
                        "RSS MiB",
                    ])
                    .style(Style::default().add_modifier(Modifier::BOLD)),
                )
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Measured frontier "),
                )
                .row_highlight_style(
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                );
            let mut state = TableState::default().with_selected(chosen.map(|_| ui.selected));
            frame.render_stateful_widget(table, panels[1], &mut state);
            let detail = chosen.map_or_else(
                || ui.status.clone(),
                |point| {
                    let settings = point
                        .build
                        .settings()
                        .map(|(name, value)| format!("{name}={value}"))
                        .collect::<Vec<_>>()
                        .join("  ");
                    format!("{}\n{settings}", ui.status)
                },
            );
            frame.render_widget(
                Paragraph::new(detail)
                    .wrap(Wrap { trim: true })
                    .block(Block::default().borders(Borders::ALL).title(" Selection ")),
                panels[2],
            );
            frame.render_widget(
                Paragraph::new(
                    "↑ ↓ select   L latency   M memory   W export build command   Q quit",
                )
                .block(Block::default().borders(Borders::ALL)),
                panels[3],
            );
        })?;
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        return Ok(())
                    }
                    KeyCode::Up => ui.selected = ui.selected.saturating_sub(1),
                    KeyCode::Down => {
                        ui.selected = (ui.selected + 1).min(front.len().saturating_sub(1))
                    }
                    KeyCode::Char('l') => {
                        ui.objective = Objective::Latency;
                        ui.selected = 0;
                    }
                    KeyCode::Char('m') => {
                        ui.objective = Objective::Memory;
                        ui.selected = 0;
                    }
                    KeyCode::Char('w') => {
                        if let Some(point) = chosen {
                            ui.status = match export(path, point) {
                                Ok(()) => format!("Wrote {}", path.display()),
                                Err(error) => {
                                    format!("Could not write {} · {error:#}", path.display())
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let query = Query::load(&args.query)?;
    if args.batch {
        let points = std::cell::RefCell::new(Vec::new());
        search::run(
            &query,
            |event| match event {
                Update::Status(message) | Update::Rejected(message) => eprintln!("{message}"),
                Update::Point(point) => points.borrow_mut().push(point),
                Update::Finished(_) => {}
            },
            &AtomicBool::new(false),
        )?;
        let points = points.into_inner();
        let front = frontier(&points, query.objective);
        if front.is_empty() {
            bail!("no feasible, verified build");
        }
        for p in front {
            println!(
                "{:.3} s · {:.2} MiB · {}",
                p.seconds,
                p.rss_kib as f64 / 1024.0,
                p.build.command()
            );
        }
        return Ok(());
    }

    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let task_stop = Arc::clone(&stop);
    let task_query = query.clone();
    let mut terminal = ratatui::try_init()?;
    let worker = std::thread::spawn(move || {
        let result = search::run(
            &task_query,
            |update| {
                let _ = tx.send(update);
            },
            &task_stop,
        );
        let _ = tx.send(Update::Finished(result));
    });
    let result = tui(&mut terminal, &query, &args.export, rx);
    stop.store(true, Ordering::Relaxed);
    let restore = ratatui::try_restore();
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("tuning worker panicked"))?;
    result?;
    restore?;
    Ok(())
}
