# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f2-256 | 384 | 1.000× | 0.998× | 0.377× | 0/24 |
| parse | numeric | mixed-256 | 64 | 0.993× | 0.995× | 0.688× | 0/24 |
| parse | numeric | f2-1 | 1024 | 0.991× | 0.998× | 0.377× | 0/24 |
| parse | numeric | f6-1 | 1024 | 0.993× | 1.000× | 0.377× | 0/24 |
| parse | numeric | scalar | 1024 | 0.982× | 1.010× | 0.442× | 0/24 |
| parse | numeric | empty | 1024 | 0.980× | 0.983× | 0.449× | 0/24 |
| parse | numeric | blob | 1024 | 1.002× | 1.003× | 0.557× | 0/24 |
| parse | numeric | small-long-pair | 1024 | 0.996× | 0.987× | 0.424× | 0/24 |
| parse | bytes | b1-8 | 512 | 0.997× | 1.004× | 0.305× | 0/24 |
| parse | bytes | b32-8 | 48 | 0.999× | 0.998× | 0.499× | 0/24 |
| parse | bytes | b1-512 | 384 | 1.011× | 1.000× | 0.412× | 0/24 |
| parse | bytes | s1-12 | 384 | 0.998× | 1.017× | 0.331× | 0/24 |
| parse | bytes | empty | 1024 | 0.998× | 0.995× | 0.481× | 0/24 |
| parse | bytes | single | 512 | 1.015× | 1.000× | 0.373× | 0/24 |
| parse | extras | unique8 | 192 | 1.001× | 1.004× | 0.524× | 0/24 |
| parse | extras | unique1024 | 4 | 0.994× | 0.997× | 0.440× | 0/24 |
| parse | extras | sentinel1024 | 4 | 0.990× | 0.983× | 0.439× | 0/24 |
| parse | extras | split1024 | 4 | 0.994× | 0.985× | 0.186× | 0/24 |
| parse | extras | long32 | 48 | 0.996× | 0.999× | 0.447× | 0/24 |
| parse | extras | draw32 | 4 | 1.002× | 1.009× | 0.451× | 0/24 |
| clone | numeric | f2-1 | 1024 | 0.985× | 0.988× | 0.384× | 0/24 |
| clone | numeric | f2-8 | 1024 | 0.980× | 0.988× | 0.538× | 0/24 |
| clone | numeric | mixed-1 | 384 | 0.999× | 0.980× | 0.288× | 0/24 |
| clone | numeric | scalar | 1024 | 0.980× | 0.985× | 0.470× | 0/24 |
| clone | numeric | empty | 1024 | 0.982× | 0.997× | 0.473× | 0/24 |
| clone | numeric | blob | 1024 | 0.991× | 1.005× | 0.591× | 0/24 |
| clone | numeric | long-pair | 1024 | 0.989× | 0.982× | 0.431× | 0/24 |
| clone | numeric | small-long-pair | 1024 | 0.985× | 0.976× | 0.465× | 0/24 |
| clone | bytes | b16-8 | 96 | 1.005× | 0.990× | 0.382× | 0/24 |
| clone | bytes | b32-8 | 48 | 1.002× | 1.001× | 0.387× | 0/24 |
| clone | bytes | b64-8 | 32 | 0.998× | 0.999× | 0.377× | 0/24 |
| clone | bytes | b32-512 | 48 | 1.007× | 1.003× | 1.013× | 0/24 |
| clone | bytes | s8-12 | 128 | 0.999× | 0.997× | 0.417× | 0/24 |
| clone | bytes | s32-12 | 48 | 0.986× | 0.982× | 0.380× | 0/24 |
| clone | bytes | empty | 1024 | 1.010× | 1.011× | 0.390× | 0/24 |
| clone | bytes | single | 512 | 0.996× | 0.998× | 0.306× | 0/24 |
| clone | extras | unique256 | 8 | 0.993× | 0.989× | 0.188× | 0/24 |
| clone | extras | unique1024 | 4 | 1.000× | 0.994× | 0.182× | 0/24 |
| clone | extras | sentinel1024 | 4 | 0.988× | 0.985× | 0.183× | 0/24 |
| clone | extras | split1024 | 4 | 0.995× | 0.994× | 0.206× | 0/24 |
| clone | extras | long32 | 48 | 0.991× | 0.993× | 1.004× | 0/24 |
