# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f6-1 | 1024 | 0.995× | 0.982× | 0.377× | 0/24 |
| parse | numeric | f2048-8 | 1024 | 0.985× | 0.988× | 0.369× | 0/24 |
| parse | numeric | f5-16 | 1024 | 0.990× | 0.985× | 0.359× | 0/24 |
| parse | numeric | mixed-1 | 384 | 0.981× | 0.982× | 0.309× | 0/24 |
| parse | numeric | scalar | 1024 | 0.973× | 0.993× | 0.443× | 0/24 |
| parse | numeric | empty | 1024 | 0.992× | 0.997× | 0.455× | 0/24 |
| parse | numeric | blob | 1024 | 0.981× | 0.990× | 0.538× | 0/24 |
| parse | numeric | suffix | 1024 | 0.996× | 0.996× | 0.324× | 0/24 |
| parse | numeric | varint | 512 | 0.927× | 0.936× | 1.170× | 0/24 |
| parse | numeric | negative-first | 1024 | 0.997× | 0.989× | 0.500× | 0/24 |
| parse | numeric | long-pair | 1024 | 0.998× | 0.999× | 0.419× | 0/24 |
| parse | numeric | small-long-pair | 1024 | 0.996× | 0.987× | 0.427× | 0/24 |
| parse | bytes | b1-8 | 512 | 1.001× | 1.025× | 0.310× | 0/24 |
| parse | bytes | b2-8 | 384 | 0.995× | 1.005× | 0.317× | 0/24 |
| parse | bytes | b4-8 | 256 | 1.003× | 1.004× | 0.317× | 0/24 |
| parse | bytes | b16-8 | 96 | 0.986× | 0.982× | 0.463× | 0/24 |
| parse | bytes | b32-8 | 48 | 0.990× | 0.994× | 0.491× | 0/24 |
| parse | bytes | b16-0 | 96 | 1.005× | 0.988× | 1.688× | 23/24 |
| parse | bytes | b1-512 | 384 | 0.997× | 1.009× | 0.409× | 0/24 |
| parse | bytes | b32-512 | 48 | 0.996× | 1.002× | 0.455× | 0/24 |
| parse | bytes | s1-12 | 384 | 1.003× | 0.988× | 0.334× | 0/24 |
| parse | bytes | empty | 1024 | 0.990× | 0.996× | 0.482× | 0/24 |
| parse | bytes | single | 512 | 0.973× | 0.977× | 0.365× | 0/24 |
| parse | extras | unique256 | 8 | 0.997× | 0.991× | 0.462× | 0/24 |
| parse | extras | unique1024 | 4 | 0.997× | 0.999× | 0.444× | 0/24 |
| parse | extras | long32 | 48 | 1.003× | 0.994× | 0.448× | 0/24 |
| parse | extras | draw4 | 4 | 0.992× | 1.003× | 1.817× | 23/24 |
| parse | extras | draw16 | 4 | 1.002× | 1.000× | 1.827× | 24/24 |
| clone | numeric | f2-256 | 384 | 0.792× | 0.786× | 2.280× | 24/24 |
| clone | numeric | f3-256 | 384 | 0.792× | 0.783× | 3.324× | 24/24 |
| clone | numeric | f6-256 | 384 | 0.781× | 0.786× | 2.048× | 24/24 |
| clone | numeric | mixed-256 | 64 | 0.761× | 0.757× | 2.962× | 24/24 |
| clone | numeric | f2-8 | 1024 | 0.994× | 1.003× | 0.538× | 0/24 |
| clone | numeric | f4-32 | 1024 | 0.990× | 0.994× | 0.954× | 0/24 |
| clone | numeric | scalar | 1024 | 1.002× | 0.998× | 0.476× | 0/24 |
| clone | numeric | empty | 1024 | 0.997× | 0.993× | 0.467× | 0/24 |
| clone | numeric | blob | 1024 | 0.984× | 0.991× | 0.580× | 0/24 |
| clone | numeric | varint | 512 | 0.866× | 0.861× | 2.505× | 24/24 |
| clone | bytes | b2-8 | 384 | 1.000× | 1.006× | 0.266× | 0/24 |
| clone | bytes | b64-8 | 32 | 0.997× | 1.004× | 0.371× | 0/24 |
| clone | bytes | b1024-0 | 4 | 0.955× | 0.984× | 6.177× | 24/24 |
| clone | bytes | empty | 1024 | 1.000× | 1.003× | 0.386× | 0/24 |
| clone | bytes | single | 512 | 0.985× | 0.987× | 0.311× | 0/24 |
| clone | extras | unique8 | 192 | 1.004× | 1.041× | 0.354× | 0/24 |
| clone | extras | unique1024 | 4 | 0.989× | 0.985× | 0.179× | 0/24 |
| clone | extras | empty1024 | 4 | 0.942× | 0.942× | 6.055× | 24/24 |
| clone | extras | sentinel1024 | 4 | 1.003× | 1.000× | 0.183× | 0/24 |
| clone | extras | split1024 | 4 | 0.999× | 1.009× | 0.207× | 0/24 |
