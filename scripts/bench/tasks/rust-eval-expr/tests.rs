#[cfg(test)]
mod bench_tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn precedence_and_associativity() {
        assert!(close(eval("1 + 2 * 3").unwrap(), 7.0));
        assert!(close(eval("(1 + 2) * 3").unwrap(), 9.0));
        assert!(close(eval("8 - 3 - 2").unwrap(), 3.0));
        assert!(close(eval("16 / 4 / 2").unwrap(), 2.0));
        assert!(close(eval("2 * (3 + 4) - 10 / 4").unwrap(), 11.5));
    }

    #[test]
    fn unary_minus_and_decimals() {
        assert!(close(eval("-3 + 5").unwrap(), 2.0));
        assert!(close(eval("-(2 + 3) * -2").unwrap(), 10.0));
        assert!(close(eval("--4").unwrap(), 4.0));
        assert!(close(eval("0.5 * 3.25").unwrap(), 1.625));
        assert!(close(eval("  42  ").unwrap(), 42.0));
    }

    #[test]
    fn errors() {
        assert_eq!(eval(""), Err(EvalError::Empty));
        assert_eq!(eval("   "), Err(EvalError::Empty));
        assert_eq!(eval("1 / 0"), Err(EvalError::DivisionByZero));
        assert_eq!(eval("1 / (2 - 2)"), Err(EvalError::DivisionByZero));
        assert_eq!(eval("2 $ 3"), Err(EvalError::UnexpectedChar('$')));
        assert_eq!(eval("(1 + 2"), Err(EvalError::UnbalancedParens));
        assert_eq!(eval("1 + 2)"), Err(EvalError::UnbalancedParens));
        assert_eq!(eval("1 +"), Err(EvalError::UnexpectedEnd));
        assert_eq!(eval("1 2"), Err(EvalError::UnexpectedToken));
    }
}
