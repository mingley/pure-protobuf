    if strip(&mut mode, "head") {
        ids.fill(-1);
        ids[0] = 7;
    } else if strip(&mut mode, "center") {
        ids.fill(-1);
        ids[n / 2] = 7;
    } else if strip(&mut mode, "penultimate") {
        ids.fill(-1);
        ids[n - 2] = 7;
    } else if strip(&mut mode, "tail") {
        ids.fill(-1);
        ids[n - 1] = 7;
    } else if strip(&mut mode, "sparse") {
        ids.fill(7);
        ids[0] = i32::MIN;
    } else if strip(&mut mode, "alternating") {
        for v in ids.iter_mut().step_by(2) {
            *v = i32::MIN;
        }
    }
