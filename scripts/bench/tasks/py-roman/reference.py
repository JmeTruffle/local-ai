_VALUES = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"),
           (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")]


def to_roman(number: int) -> str:
    if isinstance(number, bool) or not isinstance(number, int):
        raise TypeError("number must be an int")
    if not 1 <= number <= 3999:
        raise ValueError("number must be in 1..3999")
    parts = []
    for value, symbol in _VALUES:
        while number >= value:
            parts.append(symbol)
            number -= value
    return "".join(parts)


def from_roman(text: str) -> int:
    if not isinstance(text, str):
        raise TypeError("text must be a str")
    total = 0
    index = 0
    for value, symbol in _VALUES:
        while text.startswith(symbol, index):
            total += value
            index += len(symbol)
    if index != len(text) or total == 0 or to_roman(total) != text:
        raise ValueError(f"not a canonical roman numeral: {text!r}")
    return total
