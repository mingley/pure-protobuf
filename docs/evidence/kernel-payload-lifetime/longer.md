# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f2-256 | 384 | 1.004× | 1.003× | 0.382× | 0/24 |
| parse | numeric | f6-256 | 384 | 0.998× | 0.998× | 2.407× | 24/24 |
| parse | numeric | mixed-256 | 64 | 0.987× | 0.984× | 0.693× | 0/24 |
| parse | numeric | f2-1 | 1024 | 1.005× | 1.003× | 0.389× | 0/24 |
| parse | numeric | f16-8 | 1024 | 0.994× | 0.994× | 0.381× | 0/24 |
| parse | numeric | f2048-8 | 1024 | 0.994× | 0.981× | 0.368× | 0/24 |
| parse | numeric | f4-32 | 1024 | 0.989× | 0.989× | 0.354× | 0/24 |
| parse | numeric | mixed-1 | 384 | 1.017× | 1.005× | 0.325× | 0/24 |
| parse | numeric | scalar | 1024 | 0.997× | 0.995× | 0.460× | 0/24 |
| parse | numeric | empty | 1024 | 0.995× | 0.997× | 0.465× | 0/24 |
| parse | numeric | blob | 1024 | 1.003× | 1.006× | 0.566× | 0/24 |
| parse | numeric | suffix | 1024 | 1.002× | 1.000× | 0.325× | 0/24 |
| parse | numeric | suffix-wide | 1024 | 0.999× | 0.988× | 0.330× | 0/24 |
| parse | bytes | b4-8 | 256 | 1.007× | 0.999× | 0.321× | 0/24 |
| parse | bytes | b32-8 | 48 | 1.004× | 1.001× | 0.513× | 0/24 |
| parse | bytes | s8-12 | 128 | 1.000× | 1.003× | 0.588× | 0/24 |
| parse | bytes | s32-12 | 48 | 0.993× | 1.002× | 0.562× | 0/24 |
| parse | bytes | labels32 | 24 | 0.986× | 0.991× | 0.558× | 0/24 |
| parse | bytes | empty | 1024 | 1.006× | 0.998× | 0.501× | 0/24 |
| parse | bytes | single | 512 | 1.006× | 1.002× | 0.379× | 0/24 |
| parse | extras | unique1024 | 4 | 1.000× | 1.000× | 0.461× | 0/24 |
| parse | extras | empty1024 | 4 | 0.998× | 0.998× | 19.936× | 24/24 |
| parse | extras | same1024 | 4 | 1.000× | 1.001× | 1.866× | 24/24 |
| clone | numeric | f6-256 | 384 | 1.005× | 1.002× | 3.273× | 24/24 |
| clone | numeric | f4-32 | 1024 | 0.995× | 0.996× | 1.042× | 0/24 |
| clone | numeric | scalar | 1024 | 1.006× | 1.005× | 0.489× | 0/24 |
| clone | numeric | empty | 1024 | 1.010× | 1.017× | 0.489× | 0/24 |
| clone | numeric | blob | 1024 | 0.994× | 0.998× | 0.605× | 0/24 |
| clone | numeric | suffix | 1024 | 0.989× | 0.997× | 0.362× | 0/24 |
| clone | numeric | long-pair | 1024 | 1.001× | 0.998× | 0.438× | 0/24 |
| clone | bytes | b8-8 | 192 | 0.989× | 0.982× | 0.360× | 0/24 |
| clone | bytes | b32-8 | 48 | 0.982× | 0.992× | 0.398× | 0/24 |
| clone | bytes | b1-0 | 512 | 1.015× | 1.016× | 0.370× | 0/24 |
| clone | bytes | labels32 | 24 | 1.013× | 0.992× | 0.390× | 0/24 |
| clone | bytes | empty | 1024 | 0.995× | 0.997× | 0.401× | 0/24 |
| clone | bytes | single | 512 | 0.993× | 0.994× | 0.318× | 0/24 |
| clone | extras | unique1024 | 4 | 1.008× | 1.012× | 0.219× | 0/24 |
| clone | extras | draw4 | 4 | 0.998× | 0.983× | 2.051× | 24/24 |
| clone | extras | labels16 | 4 | 1.028× | 1.005× | 2.049× | 24/24 |
