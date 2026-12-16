# Archived results for 1,024 empty byte strings

[Method and interpretation](README.md) · [Raw comparison](../../kernel-dictionary-clones/README.md)

| Input | Run | CPU ns old / rerun / new | Old / new [Q1–Q3] | Rerun / new | Rerun gap | New slower than both | Batch wall p50 old / new | C ns | C / new |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| b1024-0 | Build 1 | 784.0 / 805.5 / 778.8 | 0.998 [0.928–1.011] | 1.009 | 6.0% | 9/24 | 1.000 | 6,180.0 | 7.81 |
| b1024-0 | Build 2 | 791.1 / 802.0 / 998.6 | 0.845 [0.774–0.893] | 0.858 | 4.6% | 20/24 | 0.820 | 6,192.4 | 6.27 |
| b1024-0 | Build 2 longer | 776.1 / 810.8 / 962.3 | 0.824 [0.741–0.878] | 0.802 | 10.6% | 22/24 | 0.846 | 6,380.9 | 6.61 |
| empty1024 | Build 1 | 775.0 / 782.5 / 776.4 | 0.996 [0.968–1.002] | 0.996 | 6.1% | 10/24 | 0.993 | 6,166.2 | 7.87 |
| empty1024 | Build 2 | 794.6 / 830.3 / 915.0 | 0.862 [0.785–0.998] | 0.863 | 9.2% | 16/24 | 0.859 | 6,130.9 | 6.68 |
| empty1024 | Build 2 longer | 757.3 / 774.4 / 905.0 | 0.860 [0.802–0.903] | 0.855 | 3.8% | 20/24 | 0.850 | 6,378.0 | 6.98 |
| empty1024 | Build 1 jemalloc | 842.6 / 830.0 / 821.4 | 1.015 [0.992–1.101] | 1.001 | 9.4% | 4/24 | 1.000 | 6,334.1 | 7.69 |
| empty1024 | Build 2 jemalloc | 821.7 / 829.1 / 960.0 | 0.854 [0.768–0.903] | 0.861 | 8.8% | 19/24 | 0.858 | 6,242.5 | 6.54 |

## Other controls on glibc, paired CPU ratios

| Operation | Input | Build 1 old / new | Build 1 rerun / new | Build 2 old / new | Build 2 rerun / new |
| --- | --- | ---: | ---: | ---: | ---: |
| parse | b1024-0 | 0.999 | 0.996 | 0.997 | 0.994 |
| parse | empty1024 | 1.008 | 1.002 | 0.997 | 0.997 |
| clone | b1-0 | 0.998 | 1.007 | 1.000 | 0.995 |
| clone | b16-0 | 0.997 | 1.024 | 0.989 | 1.000 |
| clone | b1024-8 | 1.005 | 0.993 | 1.013 | 1.003 |
| clone | split1024 | 0.975 | 0.964 | 1.021 | 1.021 |
| clone | unique1024 | 0.979 | 0.981 | 1.014 | 1.018 |
| clone | draw32 | 8.663 | 8.505 | 8.620 | 8.578 |

## Clone history on glibc, paired old / new CPU by build

| Comparison | b1024-0 Ir old → new | b1024-0 build 1 | Build 2 | empty1024 build 1 | Build 2 |
| --- | ---: | ---: | ---: | ---: | ---: |
| [2ead65b → fd2a25f](../../kernel-independent-bytes/README.md) | 14,104 → 25,089 | 1.264 | 1.220 | 1.265 | 1.268 |
| [68f5d1d → df02f89](../../kernel-split-values/README.md) | 25,089 → 25,089 | 0.968 | 1.003 | 0.995 | 0.994 |
| [384891a → b50394a](../../kernel-distinct-payloads/README.md) | 25,089 → 25,075 | 1.012 | 1.000 | 0.988 | 1.003 |
| [5b2f316 → 80f64fe](../../kernel-payload-lifetime/README.md) | 25,043 → 25,043 | 1.181 | 1.173 | 1.164 | 1.162 |
| [3e860a7 → 1f71a0b](../../kernel-dictionary-clones/README.md) | 25,075 → 25,075 | 0.998 | 0.845 | 0.996 | 0.862 |
