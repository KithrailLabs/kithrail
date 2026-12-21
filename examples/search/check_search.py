"""Run in a disposable task VM. One protected corpus drives both checks."""
from random import Random
from sys import argv
from time import perf_counter_ns

from search import rank


def cases():
    # The same IDs have a different input order for different queries.
    generator = Random(807)
    for index in range(1000):
        rows = [(100 + item, generator.randrange(4)) for item in range(12)]
        generator.shuffle(rows)
        yield f"station{index}", rows


def check(measure):
    elapsed = []
    for query, rows in cases():
        expected = [ident for score in (3, 2, 1, 0) for ident, value in rows if value == score]
        start = perf_counter_ns()
        actual = rank(query, list(rows))
        elapsed.append(perf_counter_ns() - start)
        if not measure and actual != expected:
            raise SystemExit(f"Stable order failed for {query}. Expected {expected}, received {actual}")
    if measure:
        # Nearest-rank p95, in milliseconds.
        print(f"{sorted(elapsed)[949] / 1_000_000:.6f}")
    else:
        print("All 1000 queries preserved the original order")


if __name__ == "__main__":
    check(argv[1] == "time")
