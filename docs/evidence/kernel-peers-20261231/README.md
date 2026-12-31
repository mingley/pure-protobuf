# Google kernel against newer C upb

Earlier studies compared pbrs with C upb 35.1 built by gcc. Newer releases
extend upb's fast parser to nested messages, and a newer clang with link-time
optimization (LTO) helps every release. This study reruns all 310 cases
against those builds.

[f40fb40e](https://github.com/mingley/pure-protobuf/commit/f40fb40ecea93acfe1211bc74f133b79b8ffd876) is the tested build. Its kernel is the
one from [short lists and small edits](../kernel-short-20261231/). Fourteen balanced
blocks and seven implementations ran on one CPU of a shared four-core x86-64
host on December 31, 2026.

- [CPU samples](kernel.csv.gz), [allocation requests](kernel-alloc.csv) and [versions](kernel-versions.txt)
- Print every case with `python3 bench/tables.py kernel docs/evidence/kernel-peers-20261231/kernel.csv.gz --cases`

## Results

| C upb build | Compiler | pbrs leads |
| --- | --- | ---: |
| 35.1, the earlier peer | gcc 13.3 | 273 of 310 |
| 35.1 | clang 22.1, LTO | 259 |
| 36.2 | clang 22.1, LTO | 256 |
| main, December 31 | clang 22.1, LTO | 254 |
| **Best of these four, per case** | | **250** |
| Same, plus main with a reused memory block | clang 22.1, LTO | 234 |

The bold row takes the build that does best against pbrs in each case. No
single C build is that good everywhere. pbrs led Google's own Rust crate in
all 310.

The last row lends every C arena the same 64 KB block, so small messages need
no allocator. An application has to arrange that itself. pbrs keeps empty
arenas on its own, so this row is the closest match for how it uses memory.

Median CPU ns, including drop. **Edit** parses, changes one field and
serializes. **Child** does the same inside a child, or appends to a repeated
group. **All** changes every child and list and up to nine fields. **Tree**
reads one nested field after requesting mutable access. Ratios are medians
of paired runs. The machine changed speed during the run, so trust them over
the times.

| Work | pbrs | 35.1 gcc | 35.1 | 36.2 | main | Google | vs best C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 692.4 | 1,973 | 1,866 | 2,055 | 2,138 | 2,880 | 2.67× |
| GoogleMessage1 proto2 · child | 906.0 | 1,981 | 1,888 | 2,045 | 2,125 | 2,884 | 2.08× |
| GoogleMessage1 proto2 · all | 1,908 | 2,185 | 2,047 | 2,207 | 2,304 | 3,142 | 1.07× |
| GoogleMessage1 proto2 · tree | 574.9 | 518.0 | 542.2 | 659.8 | 685.8 | 1,061 | 0.94× |
| GoogleMessage1 proto3 · edit | 494.9 | 1,578 | 1,388 | 1,613 | 1,532 | 2,212 | 2.78× |
| GoogleMessage1 proto3 · child | 976.1 | 2,240 | 2,087 | 2,167 | 2,271 | 3,149 | 2.13× |
| GoogleMessage1 proto3 · all | 1,882 | 2,183 | 1,946 | 2,020 | 2,155 | 3,120 | 1.05× |
| GoogleMessage1 proto3 · tree | 882.0 | 867.3 | 775.5 | 903.4 | 964.8 | 1,553 | 0.88× |
| GoogleMessage2 · edit | 585.1 | 1,968 | 2,233 | 2,203 | 1,812 | 3,670 | 3.23× |
| GoogleMessage2 · child | 1,032 | 1,844 | 1,796 | 1,833 | 1,797 | 3,219 | 1.75× |
| GoogleMessage2 · all | 2,197 | 1,897 | 1,914 | 1,907 | 1,889 | 3,423 | 0.83× |
| GoogleMessage2 · tree | 1,083 | 1,054 | 970.4 | 1,009 | 1,086 | 2,175 | 0.90× |
| gRPC request · edit | 251.4 | 682.3 | 629.3 | 623.2 | 488.6 | 1,145 | 1.95× |
| gRPC request · child | 370.3 | 697.7 | 654.4 | 590.3 | 501.8 | 1,247 | 1.35× |
| gRPC request · all | 1,280 | 1,258 | 1,086 | 989.5 | 881.8 | 2,059 | 0.69× |
| gRPC request · tree | 305.9 | 531.8 | 463.7 | 443.5 | 373.4 | 871.6 | 1.22× |
| gRPC response · edit | 150.7 | 199.3 | 178.1 | 174.1 | 170.9 | 368.5 | 1.12× |
| gRPC response · child | 241.7 | 201.0 | 182.2 | 177.7 | 173.6 | 372.3 | 0.71× |
| gRPC response · all | 387.6 | 232.1 | 213.2 | 198.4 | 223.7 | 683.8 | 0.52× |
| gRPC response · tree | 181.4 | 168.0 | 145.7 | 127.2 | 124.5 | 309.2 | 0.69× |
| Small GoogleMessage1 proto2 · edit | 167.7 | 246.4 | 221.1 | 219.1 | 217.3 | 391.4 | 1.25× |
| Small GoogleMessage1 proto2 · child | 290.7 | 375.2 | 359.9 | 360.6 | 369.8 | 640.8 | 1.27× |
| Small GoogleMessage1 proto2 · all | 413.6 | 332.8 | 319.1 | 321.2 | 307.2 | 606.2 | 0.74× |
| Small GoogleMessage1 proto2 · tree | 117.5 | 119.5 | 105.8 | 102.8 | 98.5 | 220.9 | 0.84× |
| Small GoogleMessage1 proto3 · edit | 155.3 | 238.2 | 222.4 | 197.9 | 195.4 | 378.5 | 1.27× |
| Small GoogleMessage1 proto3 · child | 193.0 | 231.1 | 289.4 | 238.8 | 191.0 | 295.6 | 1.26× |
| Small GoogleMessage1 proto3 · all | 420.6 | 378.5 | 354.5 | 337.8 | 356.5 | 549.5 | 0.84× |
| Small GoogleMessage1 proto3 · tree | 84.8 | 99.8 | 87.2 | 84.8 | 81.1 | 173.8 | 0.96× |
| Small GoogleMessage2 · edit | 158.8 | 205.3 | 178.7 | 154.0 | 148.1 | 311.1 | 0.94× |
| Small GoogleMessage2 · child | 364.5 | 252.0 | 246.4 | 230.3 | 241.7 | 514.7 | 0.63× |
| Small GoogleMessage2 · all | 613.2 | 478.4 | 418.4 | 436.1 | 446.0 | 952.4 | 0.69× |
| Small GoogleMessage2 · tree | 76.8 | 74.5 | 64.4 | 60.5 | 59.0 | 138.3 | 0.77× |
| Small gRPC request · edit | 162.3 | 126.5 | 100.9 | 98.8 | 96.6 | 234.1 | 0.60× |
| Small gRPC request · child | 239.5 | 173.3 | 153.4 | 142.9 | 148.8 | 420.6 | 0.59× |
| Small gRPC request · all | 719.4 | 445.7 | 396.2 | 360.0 | 367.7 | 797.9 | 0.51× |
| Small gRPC request · tree | 42.9 | 30.5 | 26.5 | 27.1 | 25.9 | 76.1 | 0.60× |
| Small gRPC response · edit | 188.3 | 187.5 | 158.9 | 145.6 | 142.9 | 408.2 | 0.76× |
| Small gRPC response · child | 180.2 | 115.7 | 112.8 | 92.9 | 112.6 | 273.6 | 0.50× |
| Small gRPC response · all | 248.5 | 168.8 | 156.4 | 140.9 | 153.4 | 571.0 | 0.56× |
| Small gRPC response · tree | 61.4 | 51.1 | 50.5 | 45.2 | 42.1 | 117.8 | 0.70× |

## What changed in the comparison

- **C builds:** `-O3 -flto`, clang 22.1.8 and baseline x86-64. Both sides use
  glibc's allocator. pbrs is a normal release build without LTO.
- **C driver:** it now finds the fields that it changes once, before timing.
  Before, it looked them up by number on every message, which generated C
  code does not do. That cost C time when changing every part.
- **Not covered:** Arm, profile-guided builds and generated C accessors.

## What C upb still wins

The best C build leads 60 cases.

### Changing every part: 8 of 10

| Case | pbrs | Best C | Build | vs best C |
| --- | ---: | ---: | --- | ---: |
| Small gRPC request · all | 719.4 | 360.0 | 36.2 | 0.51× |
| gRPC response · all | 387.6 | 198.4 | 36.2 | 0.52× |
| Small gRPC response · all | 248.5 | 140.9 | 36.2 | 0.56× |
| gRPC request · all | 1,280 | 881.8 | main | 0.69× |
| Small GoogleMessage2 · all | 613.2 | 418.4 | 35.1 | 0.69× |
| Small GoogleMessage1 proto2 · all | 413.6 | 307.2 | main | 0.74× |
| GoogleMessage2 · all | 2,197 | 1,914 | 35.1 | 0.83× |
| Small GoogleMessage1 proto3 · all | 420.6 | 337.8 | 36.2 | 0.84× |

C upb gives every field a fixed offset, so a setter is one store. pbrs keeps
16-byte tagged slots, which cost more to set and to serialize.

### Changing one field or child: 7 of 20

| Case | pbrs | Best C | Build | vs best C |
| --- | ---: | ---: | --- | ---: |
| Small gRPC response · child | 180.2 | 112.6 | main | 0.50× |
| Small gRPC request · child | 239.5 | 148.8 | main | 0.59× |
| Small gRPC request · edit | 162.3 | 96.6 | main | 0.60× |
| Small GoogleMessage2 · child | 364.5 | 230.3 | 36.2 | 0.63× |
| gRPC response · child | 241.7 | 173.6 | main | 0.71× |
| Small gRPC response · edit | 188.3 | 142.9 | main | 0.76× |
| Small GoogleMessage2 · edit | 158.8 | 148.1 | main | 0.94× |

pbrs checks the input, keeps it and records the change beside it. The small
inputs have 3 to 12 bytes, so there is little work to skip.

### Reading through mutable access and one plain read: 13

| Case | pbrs | Best C | Build | vs best C |
| --- | ---: | ---: | --- | ---: |
| Small gRPC request · tree | 42.9 | 25.9 | main | 0.60× |
| gRPC response · tree | 181.4 | 124.5 | main | 0.69× |
| Small gRPC response · tree | 61.4 | 42.1 | main | 0.70× |
| Small GoogleMessage2 · tree | 76.8 | 59.0 | main | 0.77× |
| Small GoogleMessage1 proto2 · tree | 117.5 | 98.5 | main | 0.84× |
| GoogleMessage1 proto3 · tree | 882.0 | 775.5 | 35.1 | 0.88× |
| GoogleMessage2 · tree | 1,083 | 970.4 | 35.1 | 0.90× |
| GoogleMessage1 proto2 · tree | 574.9 | 518.0 | 35.1 gcc | 0.94× |
| gRPC response · parse and read | 95.3 | 96.7 | main | 0.95× |
| gRPC response · clone tree | 96.0 | 90.9 | main | 0.95× |
| Small gRPC response · clone tree | 87.6 | 81.9 | main | 0.95× |
| Small GoogleMessage1 proto3 · tree | 84.8 | 81.1 | main | 0.96× |
| Small gRPC request · clone tree | 42.0 | 40.2 | main | 0.99× |

pbrs checks the whole input first and then decodes the part that is read.
C upb checks and builds in one pass, now also for nested messages on its fast
path.

### Parsing and editing lists: 9

| Case | pbrs | Best C | Build | vs best C |
| --- | ---: | ---: | --- | ---: |
| One value · first edit | 86.5 | 58.6 | main | 0.55× |
| Two lists of 8, alternating · first edit | 429.2 | 328.5 | 36.2 | 0.57× |
| Four values · first edit | 73.9 | 48.1 | main | 0.63× |
| Two lists of 8, alternating · parse and scan | 695.8 | 449.7 | 36.2 | 0.63× |
| Two lists of 8, alternating · parse | 507.2 | 335.9 | 36.2 | 0.65× |
| Eight values · first edit | 130.8 | 106.0 | 35.1 gcc | 0.81× |
| 1,024 values, some empty · parse and scan | 10,636 | 9,771 | main | 0.92× |
| 1,024 values of varied length · first edit | 7,464 | 6,906 | main | 0.93× |
| 32 long values · parse and scan | 4,356 | 4,346 | 35.1 gcc | 0.99× |

pbrs checks the values and gathers them into a shared run. C writes its final
array at once.

### Scans: 23

| Case | pbrs | Best C | Build | vs best C |
| --- | ---: | ---: | --- | ---: |
| Empty message · scan | 24.4 | 4.2 | 35.1 | 0.17× |
| One 8-byte field · scan | 17.7 | 6.1 | 35.1 | 0.34× |
| One value · scan | 23.3 | 9.5 | main | 0.40× |
| 1,024 empty values · scan | 923.6 | 378.7 | 35.1 gcc | 0.41× |
| Four values · scan | 33.9 | 19.9 | 36.2 | 0.59× |
| Two lists of 8, alternating · scan | 91.3 | 58.1 | 36.2 | 0.64× |
| Eight values · scan | 61.5 | 34.2 | 35.1 | 0.67× |
| 1,024 labels · scan | 3,154 | 2,189 | 35.1 | 0.78× |
| 1,024 values, some empty · scan | 1,997 | 1,609 | 36.2 | 0.78× |
| 1,024 draws of 32 values · scan | 4,499 | 3,571 | main | 0.79× |
| 1,024 equal values · scan | 4,125 | 3,476 | main | 0.82× |
| 1,024 draws of 16 values · scan | 4,237 | 3,600 | main | 0.84× |
| 256 values · scan | 550.7 | 470.3 | 36.2 | 0.84× |
| 1,024 values in pairs · scan | 3,923 | 3,360 | 35.1 | 0.85× |
| 1,024 marked values · scan | 1,971 | 1,702 | main | 0.85× |
| 1,024 draws of 4 values · scan | 3,851 | 3,368 | 36.2 | 0.86× |
| Two lists of 1,024, interleaved · scan | 7,124 | 6,272 | main | 0.86× |
| 1,024 values of varied length · scan | 5,521 | 4,793 | 35.1 | 0.87× |
| 1,024 values · scan | 3,554 | 3,001 | 36.2 | 0.89× |
| 32 long values · scan | 3,766 | 3,498 | 35.1 gcc | 0.90× |
| Two lists of 8, alternating · clone and scan | 213.2 | 190.0 | main | 0.91× |
| Two lists of 1,024, alternating · scan | 8,123 | 7,210 | main | 0.92× |
| One 4,096-byte field · scan | 782.1 | 793.7 | 36.2 | 0.97× |

pbrs trails in every scan of a parsed list. It finds each value in its run,
where C reads a pointer and a length from an array. With gcc, C upb 35.1 led
8 of these 22, so much of the gap comes from the newer compiler and LTO.
LTO can inline the C accessors into the loop that adds up the bytes.

## Replay

```sh
python3 -m pip install ziglang==0.17.1
PEERS="python3 -m ziglang cc -target x86_64-linux-gnu.2.39 -mcpu=baseline" \
  bash bench/kernel.sh /absolute/new/directory
```

[peers.sh](../../../bench/kernel/peers.sh) pins the three upb commits. Another clang 22
should work too, but only this one was tested.
