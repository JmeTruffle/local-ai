import heapq


class CycleError(ValueError):
    def __init__(self, nodes):
        super().__init__(f"cycle between: {', '.join(sorted(nodes))}")
        self.nodes = sorted(nodes)


def topo_sort(deps):
    graph = {}
    for node, required in deps.items():
        graph.setdefault(node, set()).update(required)
        for item in required:
            graph.setdefault(item, set())
    remaining = {node: len(required) for node, required in graph.items()}
    dependants = {node: [] for node in graph}
    for node, required in graph.items():
        for item in required:
            dependants[item].append(node)
    ready = [node for node, count in remaining.items() if count == 0]
    heapq.heapify(ready)
    order = []
    while ready:
        node = heapq.heappop(ready)
        order.append(node)
        for dependant in dependants[node]:
            remaining[dependant] -= 1
            if remaining[dependant] == 0:
                heapq.heappush(ready, dependant)
    if len(order) != len(graph):
        stuck = {node for node, count in remaining.items() if count > 0}
        # Keep only nodes on a cycle: drop those that merely wait on one.
        changed = True
        while changed:
            changed = False
            for node in list(stuck):
                if not any(node in graph[other] for other in stuck):
                    stuck.discard(node)
                    changed = True
        raise CycleError(stuck)
    return order
