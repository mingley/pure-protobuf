"""Construct identical leaf and wrapper payloads for the direct C oracle."""
LEAVES = {"empty": "", "scalar": "3a0178", "singular": "0a00", "repeated": "1200",
          "group": "1b1c", "repeated_group": "2324", "scalar_map": "32020801",
          "message_map": "2a0408011200", "empty_map": "", "empty_repeated": "",
          "empty_repeated_group": ""}


def c_input(mode, shape, layers, leaf):
    if mode == "build":
        return f"{mode} {shape} {layers} {LEAVES[shape] or '-'}\n"
    wire = bytes.fromhex("" if leaf == "-" else leaf)
    for _ in range(layers):
        length = len(wire)
        prefix = bytearray([10])
        while length >= 128:
            prefix.append(128 | (length & 127))
            length >>= 7
        prefix.append(length)
        wire = prefix + wire
    return f"{mode} {shape} {layers} {wire.hex() or '-'}\n"
