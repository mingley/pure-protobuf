# Allocation, instruction and latency measurements

**[PK-33b](README.md) · local dev-loop · December 15, 2026**

Each cell gives **before / after / Prost**. [Before](base.json) uses
`1836d39`, [after](trial.json) uses `26dd77a` and [Prost](prost.json)
uses 0.14.6. All use the same [probe](edit.rs). [Replay the data](README.md#reproduce)
to see paired CPU changes for each operation.

## What each row measures

A new `Large` is prepared for each sample. A slice is passed to both
parsers by default. `shared-` passes a clone of the same kind of
`Bytes` buffer with a second live owner. Each implementation can decide
what to copy. The preflight compares all four input messages and two
post-edit writes byte for byte and checks the sums and shared source.

| Row | Timed work | Setup outside the sample |
| --- | --- | --- |
| `parse` | Parse and drop | Input buffer |
| `read` | Sum all counts | Parse |
| `append` | Append 99 to each record | Parse and sum |
| `write` / `rewrite` | First / second encode into an empty vector and drop output | Parse, sum and append, plus one write for `rewrite` |
| `edit` | Parse, sum, append, encode into an empty vector and drop | Input buffer |
| `first` / `again` | First / second encode of unedited message into an empty vector and drop output | Parse, plus one write for `again` |
| `forward` | Parse and encode into an empty vector and drop | Input buffer |
| `mixed` / `long` / `singles` | Full edit of a modified fixture | Input buffer |
| `signed` / `prefilled` | Write 640 signed / unsigned varints, without framing | Vector with three bytes and capacity 4,096 |

`mixed` uses one value of each width from one to five bytes per record.
`long` puts 512 such groups into a single record. `singles` uses four
single-byte counts per record. The prefilled controls compare a
`PackedCodec` call with a loop over Prost's scalar encoder. Negative
`int32` values use ten bytes. These controls are outside the SX score.

## Work per operation

The proof allocator records four operations and counts allocations
and reallocations. Callgrind records eight operations with collection
enabled only inside `record_window`. Instruction counts are simulated
and rounded here. Each phase has its own sampling overhead. The full
operation is timed independently.

| Work | Requests | Bytes | Instructions |
| --- | ---: | ---: | ---: |
| parse | 4,005 / 4,005 / 3,812 | 551,776 / 551,776 / 353,689 | 3,201,395 / 3,201,395 / 3,345,424 |
| read | 1,025 / 1,025 / 0 | 29,200 / 29,200 / 0 | 631,680 / 631,680 / 41,832 |
| append | 400 / 400 / 400 | 19,200 / 19,200 / 19,200 | 251,793 / 251,793 / 173,305 |
| write | 1,985 / 1,014 / 14 | 278,393 / 270,161 / 253,929 | 1,283,301 / 1,212,990 / 1,319,004 |
| rewrite | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 453,025 / 450,697 / 1,298,335 |
| edit | 7,415 / 6,444 / 4,226 | 878,569 / 870,337 / 626,818 | 5,673,419 / 5,602,896 / 4,910,573 |
| first | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 995,979 / 995,979 / 1,258,412 |
| again | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 466,345 / 466,345 / 1,257,836 |
| forward | 4,019 / 4,019 / 3,826 | 805,705 / 805,705 / 607,618 | 4,201,351 / 4,201,351 / 4,653,965 |
| shared-parse | 4,003 / 4,003 / 3,811 | 351,248 / 351,248 / 337,305 | 3,100,518 / 3,100,518 / 3,500,631 |
| shared-read | 1,025 / 1,025 / 0 | 29,200 / 29,200 / 0 | 635,492 / 635,492 / 41,832 |
| shared-append | 400 / 400 / 400 | 19,200 / 19,200 / 19,200 | 356,128 / 356,128 / 176,002 |
| shared-write | 1,985 / 1,014 / 14 | 278,393 / 270,161 / 253,929 | 1,299,215 / 1,220,083 / 1,317,836 |
| shared-rewrite | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 442,902 / 442,763 / 1,297,024 |
| shared-edit | 7,413 / 6,442 / 4,225 | 678,041 / 669,809 / 610,434 | 5,568,797 / 5,472,469 / 5,066,707 |
| shared-first | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 981,641 / 981,641 / 1,240,637 |
| shared-again | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 458,802 / 458,802 / 1,240,072 |
| shared-forward | 4,017 / 4,017 / 3,825 | 605,177 / 605,177 / 591,234 | 4,086,136 / 4,086,136 / 4,739,578 |
| mixed | 8,019 / 7,019 / 4,026 | 879,049 / 871,049 / 614,018 | 5,904,036 / 5,846,990 / 4,833,180 |
| long | 33 / 24 / 28 | 135,853 / 131,765 / 106,055 | 359,036 / 351,913 / 487,896 |
| singles | 7,019 / 7,019 / 4,026 | 845,569 / 845,569 / 614,018 | 5,487,015 / 5,511,015 / 4,377,638 |
| signed | 0 / 0 / 0 | 0 / 0 / 0 | 25,576 / 25,572 / 49,345 |
| prefilled | 0 / 0 / 0 | 0 / 0 / 0 | 26,041 / 26,061 / 35,513 |

## CPU and wall time

Within each block, the probe ran 201 samples per operation and build,
with setup outside the window. Each table shows medians over six
blocks, one block per ordering of the three builds. CPU is mean
process time per operation in that block. p50 and p99 are within-block
wall time percentiles. Clocks, scheduling and shared hosting can
dominate short samples and tails. Each CPU ran its own six blocks.

### [CPU 2](times.jsonl)

| Time | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: |
| parse | 380,620 / 403,124 / 322,541 | 312,504 / 315,474 / 266,566 | 1,923,098 / 1,222,986 / 1,201,178 |
| read | 47,804 / 56,764 / 3,697 | 42,940 / 44,072 / 2,454 | 124,717 / 211,918 / 8,232 |
| append | 21,918 / 24,729 / 10,686 | 16,339 / 16,495 / 9,158 | 93,195 / 75,413 / 31,272 |
| write | 148,329 / 135,823 / 145,950 | 119,870 / 114,122 / 112,334 | 533,876 / 388,202 / 534,884 |
| rewrite | 35,370 / 36,853 / 112,803 | 29,874 / 32,068 / 85,714 | 111,478 / 117,872 / 337,677 |
| edit | 536,540 / 497,742 / 478,037 | 477,662 / 467,522 / 411,062 | 1,341,945 / 774,768 / 1,469,776 |
| first | 110,024 / 104,775 / 130,729 | 100,045 / 92,228 / 107,712 | 325,684 / 351,964 / 318,724 |
| again | 35,171 / 35,195 / 102,808 | 28,372 / 31,358 / 83,160 | 87,301 / 105,774 / 289,249 |
| forward | 461,414 / 454,567 / 431,270 | 414,142 / 414,177 / 374,428 | 957,167 / 803,291 / 806,316 |
| shared-parse | 317,329 / 300,068 / 309,152 | 260,472 / 256,856 / 278,184 | 1,421,074 / 639,050 / 630,382 |
| shared-read | 52,801 / 49,185 / 3,481 | 42,338 / 42,418 / 2,298 | 174,002 / 166,400 / 5,058 |
| shared-append | 22,060 / 23,576 / 12,097 | 19,510 / 19,710 / 9,319 | 70,916 / 91,898 / 51,307 |
| shared-write | 136,565 / 123,186 / 119,806 | 118,538 / 107,502 / 103,886 | 334,357 / 272,724 / 263,701 |
| shared-rewrite | 35,191 / 35,890 / 100,638 | 30,156 / 31,237 / 86,244 | 110,811 / 69,805 / 230,131 |
| shared-edit | 533,784 / 506,499 / 465,278 | 476,145 / 443,300 / 405,064 | 1,655,561 / 1,236,962 / 1,609,542 |
| shared-first | 106,777 / 105,099 / 134,810 | 93,786 / 95,224 / 111,312 | 254,537 / 207,316 / 388,232 |
| shared-again | 33,227 / 40,279 / 92,870 | 29,690 / 31,297 / 82,249 | 80,516 / 132,344 / 198,768 |
| shared-forward | 426,639 / 419,143 / 452,550 | 362,414 / 370,546 / 403,661 | 1,009,716 / 1,131,804 / 1,606,086 |
| mixed | 462,152 / 506,812 / 406,886 | 422,058 / 434,708 / 374,202 | 737,878 / 2,434,986 / 822,660 |
| long | 24,512 / 20,537 / 33,639 | 17,487 / 17,361 / 28,844 | 71,628 / 89,990 / 124,152 |
| singles | 496,597 / 473,923 / 407,726 | 426,660 / 441,008 / 335,052 | 1,008,740 / 926,476 / 1,534,600 |
| signed | 1,924 / 1,646 / 3,340 | 1,312 / 1,312 / 2,454 | 2,639 / 1,392 / 17,927 |
| prefilled | 1,642 / 1,666 / 2,646 | 1,382 / 1,473 / 2,243 | 2,068 / 1,542 / 3,104 |

### [CPU 1](cpu1.jsonl)

| Time | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: |
| parse | 371,607 / 336,121 / 320,603 | 311,919 / 306,385 / 263,365 | 1,171,464 / 644,613 / 947,002 |
| read | 54,567 / 50,367 / 3,847 | 43,335 / 43,585 / 2,378 | 190,556 / 185,383 / 23,961 |
| append | 19,015 / 20,171 / 10,438 | 16,270 / 16,440 / 9,114 | 68,098 / 99,394 / 29,514 |
| write | 136,526 / 145,574 / 123,457 | 120,206 / 114,332 / 107,667 | 316,716 / 426,085 / 282,228 |
| rewrite | 37,275 / 36,725 / 107,646 | 30,150 / 32,418 / 85,904 | 137,536 / 118,533 / 263,926 |
| edit | 586,943 / 522,616 / 474,567 | 498,093 / 474,382 / 402,784 | 1,604,381 / 981,985 / 1,253,858 |
| first | 108,401 / 111,339 / 128,393 | 90,030 / 91,968 / 108,198 | 333,215 / 321,152 / 355,504 |
| again | 32,319 / 38,435 / 93,432 | 29,479 / 31,382 / 81,983 | 57,862 / 120,150 / 210,441 |
| forward | 450,445 / 442,776 / 426,858 | 411,483 / 398,398 / 379,800 | 766,736 / 1,232,741 / 787,903 |
| shared-parse | 269,271 / 299,201 / 304,896 | 255,724 / 254,097 / 274,982 | 517,722 / 677,728 / 603,986 |
| shared-read | 46,805 / 47,287 / 3,167 | 41,607 / 41,678 / 2,318 | 104,878 / 99,915 / 8,112 |
| shared-append | 22,835 / 21,801 / 11,216 | 19,675 / 19,524 / 9,289 | 75,198 / 52,368 / 38,888 |
| shared-write | 149,081 / 121,190 / 113,347 | 117,361 / 107,366 / 102,574 | 340,912 / 243,896 / 220,026 |
| shared-rewrite | 33,794 / 36,202 / 102,165 | 29,815 / 31,186 / 84,287 | 112,464 / 94,112 / 210,446 |
| shared-edit | 507,412 / 492,223 / 490,701 | 445,650 / 445,390 / 409,194 | 1,984,270 / 1,114,163 / 1,630,443 |
| shared-first | 113,302 / 106,471 / 122,583 | 93,360 / 94,852 / 109,349 | 328,448 / 260,036 / 232,314 |
| shared-again | 33,407 / 39,728 / 100,357 | 28,563 / 31,648 / 83,410 | 99,520 / 194,642 / 254,235 |
| shared-forward | 416,782 / 415,839 / 500,252 | 369,014 / 377,271 / 404,007 | 910,072 / 787,974 / 1,945,056 |
| mixed | 486,107 / 486,544 / 402,702 | 426,400 / 423,812 / 364,508 | 1,450,584 / 1,565,956 / 783,201 |
| long | 20,072 / 19,205 / 34,145 | 17,426 / 17,306 / 28,834 | 71,708 / 67,867 / 132,034 |
| singles | 451,908 / 505,904 / 385,016 | 414,192 / 430,196 / 329,160 | 737,668 / 1,324,502 / 792,608 |
| signed | 1,587 / 1,573 / 2,941 | 1,312 / 1,317 / 2,429 | 2,328 / 1,792 / 4,777 |
| prefilled | 1,632 / 1,814 / 2,353 | 1,392 / 1,472 / 1,943 | 1,438 / 2,914 / 2,789 |
