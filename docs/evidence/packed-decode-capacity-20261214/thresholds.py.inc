    # Each tuple holds a negative ID count and a short suffix length.
    wide = varint(2**64 - 1)
    for count, short in ((8, 10), (8, 16), (9, 0), (9, 1), (9, 16),
                         (15, 9), (15, 10), (15, 11), (16, 0), (16, 1)):
        data = wide * count
        other = b"\x07" * short
        yield packed(data + other), True, True
        yield packed(other + data), True, True
        yield packed(data[:80]) + packed(data[80:] + other), True, True
        yield packed(data + other + b"\x80"), False, True
        yield packed(other + data[:-1]), False, True
        # Nonminimal ten-byte encodings are valid and serialize minimally.
        yield packed((b"\x80" * 9 + b"\x00") * count + other), True, True
