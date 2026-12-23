#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RleError {
    DigitInInput,
    MissingCount,
    ZeroCount,
    TrailingCount,
    CountTooLarge,
}

const MAX_COUNT: u64 = 1_000_000;

pub fn compress(input: &str) -> Result<String, RleError> {
    let mut out = String::new();
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            return Err(RleError::DigitInInput);
        }
        let mut count = 1;
        while chars.peek() == Some(&c) {
            chars.next();
            count += 1;
        }
        out.push_str(&count.to_string());
        out.push(c);
    }
    Ok(out)
}

pub fn decompress(input: &str) -> Result<String, RleError> {
    let mut out = String::new();
    let mut digits = String::new();
    for c in input.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if digits.is_empty() {
            return Err(RleError::MissingCount);
        }
        if digits.starts_with('0') {
            return Err(RleError::ZeroCount);
        }
        let count: u64 = digits.parse().map_err(|_| RleError::CountTooLarge)?;
        if count > MAX_COUNT {
            return Err(RleError::CountTooLarge);
        }
        for _ in 0..count {
            out.push(c);
        }
        digits.clear();
    }
    if !digits.is_empty() {
        return Err(RleError::TrailingCount);
    }
    Ok(out)
}
