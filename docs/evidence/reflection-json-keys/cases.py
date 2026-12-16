"""Additional root-name cases for the PK-16b consumer."""
for spelling, name, unknown in (
    ("raw", "responseSize", "unknown"),
    ("escaped", r"response\u0053ize", r"\u0075nknown"),
    ("proto", r"response\u005fsize", "unknown"),
):
    for n in (0, 1, 2, 8, 16):
        pairs = [f'"{name}":7', *(f'"{unknown}{i:02}":1' for i in range(n))]
        for direction in ("asc", "desc") if n else ("asc",):
            text = ",".join(pairs if direction == "asc" else reversed(pairs))
            print(f"{spelling}-{n}-{direction} grpc ignore 1007 1007 {{{text}}}")
