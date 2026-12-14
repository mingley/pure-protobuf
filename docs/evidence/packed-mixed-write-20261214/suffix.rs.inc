    if strip(&mut mode, "lastneg") {
        ids[n - 1] = -1;
    } else if strip(&mut mode, "lastmax") {
        ids[n - 1] = i32::MAX;
    } else if strip(&mut mode, "both") {
        ids[n - 2] = 128;
        ids[n - 1] = -1;
    }
