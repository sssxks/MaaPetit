from collections.abc import Iterable

class PlacementError(Exception): ...

def flower_targets(
    rows: object, cols: object, cells: object, obstacles: object, names: list[str],
) -> list[tuple[str, int, int]]: ...

def flower_inventory(
    stacks: Iterable[tuple[str, bool, int | None]], required: list[tuple[str, int]],
) -> dict[str, int]: ...
