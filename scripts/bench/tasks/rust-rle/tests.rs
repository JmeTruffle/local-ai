#[cfg(test)]
mod bench_tests {
    use super::*;

    #[test]
    fn compresses_runs() {
        assert_eq!(compress("aaabcc").unwrap(), "3a1b2c");
        assert_eq!(compress("").unwrap(), "");
        assert_eq!(compress("ёёжжж").unwrap(), "2ё3ж");
        assert_eq!(compress(&"x".repeat(12)).unwrap(), "12x");
        assert_eq!(compress("a a").unwrap(), "1a1 1a");
    }

    #[test]
    fn rejects_digits_in_input() {
        assert_eq!(compress("ab1"), Err(RleError::DigitInInput));
    }

    #[test]
    fn decompresses() {
        assert_eq!(decompress("3a1b2c").unwrap(), "aaabcc");
        assert_eq!(decompress("").unwrap(), "");
        assert_eq!(decompress("10z").unwrap(), "z".repeat(10));
        assert_eq!(decompress("2ё1 ").unwrap(), "ёё ");
    }

    #[test]
    fn decompress_errors() {
        assert_eq!(decompress("a"), Err(RleError::MissingCount));
        assert_eq!(decompress("2a b"), Err(RleError::MissingCount));
        assert_eq!(decompress("0a"), Err(RleError::ZeroCount));
        assert_eq!(decompress("03a"), Err(RleError::ZeroCount));
        assert_eq!(decompress("3a4"), Err(RleError::TrailingCount));
        assert_eq!(decompress("99999999999999999999a"), Err(RleError::CountTooLarge));
    }

    #[test]
    fn round_trip() {
        for text in ["hello", "mississippi", "Привет, мир", "zzzzzzzzzzzzzzzzzzzzzzzzzz"] {
            assert_eq!(decompress(&compress(text).unwrap()).unwrap(), text);
        }
    }
}
