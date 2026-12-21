"""A slow catalog search with stable ties. Only this file is editable."""
from time import sleep


def rank(query, matches):
    if query.endswith("0"):
        # Model the extra round trip on a cache miss.
        sleep(0.135)
    return [row[0] for row in sorted(matches, key=lambda row: -row[1])]
