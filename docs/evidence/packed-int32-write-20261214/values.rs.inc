    let mut ids = ids;
    if strip(&mut mode, "wide") {
        ids.fill(300);
    } else if strip(&mut mode, "negative") {
        ids.fill(-1);
    } else if strip(&mut mode, "mixed") {
        for (i, v) in ids.iter_mut().enumerate() {
            *v = [0, 128, -1, i32::MAX, 7][i % 5];
        }
    } else if strip(&mut mode, "late") {
        *ids.last_mut().unwrap() = 128;
    } else if strip(&mut mode, "short") {
        ids.fill(127);
    }
