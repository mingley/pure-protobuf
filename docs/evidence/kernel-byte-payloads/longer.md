# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f5-16 | 1024 | 0.994× | 0.994× | 0.364× | 0/24 |
| parse | numeric | mixed-1 | 384 | 1.032× | 1.003× | 0.318× | 0/24 |
| parse | numeric | scalar | 1024 | 1.000× | 0.990× | 0.447× | 0/24 |
| parse | numeric | empty | 1024 | 0.994× | 0.996× | 0.460× | 0/24 |
| parse | numeric | blob | 1024 | 0.963× | 0.961× | 0.548× | 0/24 |
| parse | numeric | suffix | 1024 | 0.993× | 0.980× | 0.322× | 0/24 |
| parse | bytes | b32-512 | 48 | 0.983× | 0.987× | 0.439× | 0/24 |
| parse | bytes | empty | 1024 | 1.022× | 1.017× | 0.489× | 0/24 |
| parse | bytes | single | 512 | 0.996× | 0.997× | 0.374× | 0/24 |
| parse | extras | unique1024 | 4 | 1.097× | 1.090× | 0.443× | 0/24 |
| parse | extras | long32 | 48 | 0.979× | 0.984× | 0.441× | 0/24 |
| clone | numeric | f2-1 | 1024 | 1.002× | 0.992× | 0.392× | 0/24 |
| clone | numeric | f6-1 | 1024 | 0.990× | 0.986× | 0.378× | 0/24 |
| clone | numeric | mixed-1 | 384 | 0.980× | 0.984× | 0.292× | 0/24 |
| clone | numeric | scalar | 1024 | 0.980× | 0.986× | 0.466× | 0/24 |
| clone | numeric | empty | 1024 | 0.990× | 0.979× | 0.470× | 0/24 |
| clone | numeric | blob | 1024 | 0.966× | 0.972× | 0.581× | 0/24 |
| clone | numeric | suffix-wide | 1024 | 0.991× | 1.001× | 0.340× | 0/24 |
| clone | bytes | b1-8 | 512 | 0.987× | 0.974× | 0.264× | 0/24 |
| clone | bytes | b2-8 | 384 | 1.003× | 0.999× | 0.264× | 0/24 |
| clone | bytes | b1-0 | 512 | 0.982× | 0.991× | 0.289× | 0/24 |
| clone | bytes | b1-512 | 384 | 0.945× | 0.978× | 0.369× | 0/24 |
| clone | bytes | s1-12 | 384 | 0.976× | 0.965× | 0.266× | 0/24 |
| clone | bytes | labels1 | 256 | 1.000× | 1.007× | 0.250× | 0/24 |
| clone | bytes | empty | 1024 | 0.998× | 0.997× | 0.388× | 0/24 |
| clone | bytes | single | 512 | 1.015× | 1.014× | 0.313× | 0/24 |
| clone | extras | unique1024 | 4 | 1.473× | 1.461× | 0.179× | 0/24 |
