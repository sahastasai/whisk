//! Build-time resource knobs shared by the solver and build explorer.

pub struct Knob {
    pub name: &'static str,
    pub env: &'static str,
    pub default: usize,
    min: usize,
    max: usize,
    power_of_two: bool,
}

impl Knob {
    pub const fn accepts(&self, value: usize) -> bool {
        value >= self.min
            && value <= self.max
            && (!self.power_of_two || value == 0 || value.is_power_of_two())
    }

    const fn read(&self, raw: Option<&str>) -> usize {
        let Some(raw) = raw else { return self.default };
        let mut value = 0usize;
        let mut i = 0;
        let digits = raw.as_bytes();
        assert!(
            !digits.is_empty(),
            "build setting must be an unsigned integer"
        );
        while i < digits.len() {
            let digit = digits[i];
            assert!(
                digit >= b'0' && digit <= b'9',
                "build setting must be an unsigned integer"
            );
            let digit = (digit - b'0') as usize;
            assert!(
                digit <= self.max && value <= (self.max - digit) / 10,
                "build setting exceeds its supported range"
            );
            value = value * 10 + digit;
            i += 1;
        }
        assert!(
            self.accepts(value),
            "build setting must satisfy its range and power-of-two restriction"
        );
        value
    }
}

macro_rules! resource_knobs {
    ($($constant:ident, $name:literal, $default:expr, $min:expr, $max:expr, $power:expr;)*) => {
        pub const KNOBS: &[Knob] = &[$(Knob {
            name: $name,
            env: concat!("FLUIDO_BUILD_", stringify!($constant)),
            default: $default,
            min: $min,
            max: $max,
            power_of_two: $power,
        }),*];

        $(pub const $constant: usize = Knob {
            name: $name,
            env: concat!("FLUIDO_BUILD_", stringify!($constant)),
            default: $default,
            min: $min,
            max: $max,
            power_of_two: $power,
        }.read(option_env!(concat!("FLUIDO_BUILD_", stringify!($constant))));)*
    };
}

resource_knobs! {
    WORKERS, "workers", 8, 1, 64, false;
    DENSE_NODES, "dense_nodes", 35_000, 0, u32::MAX as usize, false;
    MEMO_SLOTS, "memo_slots", 16_384, 0, 1 << 24, true;
    PINNED_ENTRIES, "pinned_entries", 16, 0, 1 << 20, false;
    STORAGE_MIB, "storage_mib", 32, 1, 1 << 20, false;
    BATCH_PARALLEL_MIN, "batch_parallel_min", 8, 1, u32::MAX as usize, false;
    PINNED_MAX_TERMS, "pinned_max_terms", 512, 0, 1 << 24, false;
    STORAGE_COUNT_STEPS, "storage_count_steps", 1024, 0, 1 << 20, false;
    STORAGE_FEASIBILITY_MIN, "storage_feasibility_min", 512, 0, u32::MAX as usize, false;
    STORAGE_FAILED_STATES, "storage_failed_states", 8192, 0, 1 << 20, false;
}
