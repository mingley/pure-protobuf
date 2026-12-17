# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f2-8 | 1024 | 1.006× | 1.003× | 0.375× | 0/24 |
| parse | numeric | scalar | 1024 | 0.992× | 0.996× | 0.457× | 0/24 |
| parse | numeric | empty | 1024 | 1.023× | 1.000× | 0.458× | 0/24 |
| parse | numeric | blob | 1024 | 1.012× | 1.005× | 0.569× | 0/24 |
| parse | numeric | varint | 512 | 1.002× | 0.999× | 1.277× | 0/24 |
| parse | numeric | negative-first | 1024 | 0.992× | 0.993× | 0.503× | 0/24 |
| parse | numeric | small-long-pair | 1024 | 1.002× | 1.008× | 0.431× | 0/24 |
| parse | bytes | b16-8 | 96 | 1.001× | 0.995× | 0.478× | 0/24 |
| parse | bytes | b1024-8 | 4 | 1.000× | 1.002× | 2.154× | 24/24 |
| parse | bytes | b1-0 | 512 | 1.008× | 1.003× | 0.401× | 0/24 |
| parse | bytes | b32-512 | 48 | 0.990× | 0.999× | 0.474× | 0/24 |
| parse | bytes | s1-12 | 384 | 1.014× | 0.996× | 0.338× | 0/24 |
| parse | bytes | empty | 1024 | 0.989× | 1.001× | 0.490× | 0/24 |
| parse | bytes | single | 512 | 1.008× | 0.993× | 0.384× | 0/24 |
| parse | extras | unique256 | 8 | 1.000× | 0.998× | 0.473× | 0/24 |
| parse | extras | unique1024 | 4 | 1.006× | 1.009× | 0.455× | 0/24 |
| parse | extras | pairs1024 | 4 | 1.008× | 1.003× | 0.458× | 0/24 |
| parse | extras | long32 | 48 | 1.024× | 0.999× | 0.479× | 0/24 |
| parse | extras | draw16 | 4 | 1.000× | 1.005× | 2.136× | 24/24 |
| clone | numeric | f2-8 | 1024 | 0.999× | 1.008× | 0.558× | 0/24 |
| clone | numeric | f2048-8 | 1024 | 0.983× | 0.991× | 0.632× | 0/24 |
| clone | numeric | scalar | 1024 | 0.998× | 0.993× | 0.490× | 0/24 |
| clone | numeric | empty | 1024 | 1.001× | 1.012× | 0.493× | 0/24 |
| clone | numeric | blob | 1024 | 0.998× | 0.988× | 0.605× | 0/24 |
| clone | numeric | suffix | 1024 | 0.994× | 0.997× | 0.351× | 0/24 |
| clone | numeric | long-pair | 1024 | 0.995× | 1.010× | 0.445× | 0/24 |
| clone | bytes | b8-8 | 192 | 1.009× | 1.022× | 0.365× | 0/24 |
| clone | bytes | b32-8 | 48 | 1.001× | 1.000× | 0.401× | 0/24 |
| clone | bytes | b64-8 | 32 | 0.995× | 1.005× | 0.387× | 0/24 |
| clone | bytes | b16-0 | 96 | 1.063× | 1.052× | 1.364× | 0/24 |
| clone | bytes | b1024-0 | 4 | 0.855× | 0.886× | 6.911× | 24/24 |
| clone | bytes | empty | 1024 | 1.007× | 1.006× | 0.400× | 0/24 |
| clone | bytes | single | 512 | 1.005× | 1.010× | 0.321× | 0/24 |
| clone | extras | unique256 | 8 | 0.981× | 0.984× | 0.240× | 0/24 |
| clone | extras | unique1024 | 4 | 0.979× | 0.974× | 0.235× | 0/24 |
| clone | extras | empty1024 | 4 | 0.840× | 0.861× | 6.890× | 24/24 |
| clone | extras | sentinel1024 | 4 | 0.979× | 0.986× | 0.238× | 0/24 |
| clone | extras | draw4 | 4 | 0.986× | 0.991× | 2.058× | 24/24 |
| clone | extras | draw16 | 4 | 0.996× | 0.996× | 2.056× | 23/24 |
