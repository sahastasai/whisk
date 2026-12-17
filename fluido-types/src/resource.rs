//! Build-time resource knobs. Each one changes workspace or reuse, not the recipes considered.

const fn setting(raw: Option<&str>, default: usize, min: usize, max: usize) -> usize {
    let Some(raw) = raw else { return default };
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
        value = value * 10 + (digit - b'0') as usize;
        assert!(value <= max, "build setting exceeds its supported range");
        i += 1;
    }
    assert!(value >= min, "build setting is below its supported range");
    value
}

pub const WORKERS: usize = setting(option_env!("FLUIDO_BUILD_WORKERS"), 8, 1, 64);
pub const DENSE_NODES: usize = setting(
    option_env!("FLUIDO_BUILD_DENSE_NODES"),
    35_000,
    0,
    u32::MAX as usize,
);
pub const MEMO_SLOTS: usize = setting(option_env!("FLUIDO_BUILD_MEMO_SLOTS"), 16_384, 0, 1 << 24);
pub const PINNED_ENTRIES: usize =
    setting(option_env!("FLUIDO_BUILD_PINNED_ENTRIES"), 16, 0, 1 << 20);
pub const STORAGE_MIB: usize = setting(option_env!("FLUIDO_BUILD_STORAGE_MIB"), 32, 1, 1 << 20);

const _: () = assert!(
    MEMO_SLOTS == 0 || MEMO_SLOTS.is_power_of_two(),
    "FLUIDO_BUILD_MEMO_SLOTS must be zero or a power of two"
);
