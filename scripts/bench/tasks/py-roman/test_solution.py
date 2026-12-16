import unittest

from solution import from_roman, to_roman


class RomanTests(unittest.TestCase):
    def test_to_roman(self):
        cases = {1: "I", 4: "IV", 9: "IX", 14: "XIV", 40: "XL", 90: "XC", 400: "CD",
                 944: "CMXLIV", 1994: "MCMXCIV", 2026: "MMXXVI", 3999: "MMMCMXCIX"}
        for number, text in cases.items():
            self.assertEqual(to_roman(number), text, number)

    def test_round_trip(self):
        for number in range(1, 4000):
            self.assertEqual(from_roman(to_roman(number)), number)

    def test_to_roman_rejects(self):
        for bad in (0, -5, 4000):
            with self.assertRaises(ValueError):
                to_roman(bad)
        for bad in (1.0, "5", True, None):
            with self.assertRaises(TypeError):
                to_roman(bad)

    def test_from_roman_rejects_non_canonical(self):
        for bad in ("", "IIII", "VV", "IC", "IL", "XM", "MMMM", "iv", "ABC", "IIV", "VX", " X"):
            with self.assertRaises(ValueError, msg=bad):
                from_roman(bad)

    def test_from_roman_type(self):
        with self.assertRaises(TypeError):
            from_roman(10)


if __name__ == "__main__":
    unittest.main()
