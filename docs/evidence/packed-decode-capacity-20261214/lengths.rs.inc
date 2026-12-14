    // Fifteen ten-byte varints plus 9, 10 or 11 one-byte values.
    if strip(&mut mode, "front") {
        ids.fill(7);
        ids[..15].fill(-1);
    } else if strip(&mut mode, "rear") {
        ids.fill(7);
        ids[n - 15..].fill(-1);
    } else if strip(&mut mode, "nine") {
        ids.fill(7);
        ids[..9].fill(i32::MIN);
    } else if strip(&mut mode, "eight") {
        ids.fill(7);
        ids[..8].fill(-1);
    } else if strip(&mut mode, "few") {
        ids.fill(7);
        ids[..4].fill(-1);
    } else if strip(&mut mode, "plus") {
        ids.fill(-1);
        ids[n - 1] = 7;
    } else if strip(&mut mode, "zig") {
        ids.fill(7);
        for value in ids.iter_mut().step_by(2) {
            *value = -1;
        }
    }
