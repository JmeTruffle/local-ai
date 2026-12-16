import unittest

from solution import CycleError, topo_sort


class TopoSortTests(unittest.TestCase):
    def test_orders_dependencies_first(self):
        deps = {"app": ["lib", "utils"], "lib": ["utils"], "utils": []}
        self.assertEqual(topo_sort(deps), ["utils", "lib", "app"])

    def test_includes_nodes_only_named_as_dependencies(self):
        self.assertEqual(topo_sort({"b": ["a"]}), ["a", "b"])

    def test_ties_break_alphabetically(self):
        deps = {"d": [], "c": [], "b": ["c", "d"], "a": ["d"]}
        self.assertEqual(topo_sort(deps), ["c", "d", "a", "b"])

    def test_empty(self):
        self.assertEqual(topo_sort({}), [])

    def test_duplicate_dependencies(self):
        self.assertEqual(topo_sort({"x": ["y", "y"]}), ["y", "x"])

    def test_cycle_reports_its_nodes(self):
        with self.assertRaises(CycleError) as raised:
            topo_sort({"a": ["b"], "b": ["c"], "c": ["a"], "z": []})
        self.assertIsInstance(raised.exception, ValueError)
        self.assertEqual(sorted(raised.exception.nodes), ["a", "b", "c"])

    def test_self_loop(self):
        with self.assertRaises(CycleError) as raised:
            topo_sort({"a": ["a"]})
        self.assertEqual(raised.exception.nodes, ["a"])

    def test_input_not_modified(self):
        deps = {"a": ["b"]}
        topo_sort(deps)
        self.assertEqual(deps, {"a": ["b"]})


if __name__ == "__main__":
    unittest.main()
