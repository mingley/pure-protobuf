# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f3-256 | 384 | 1.010× | 1.010× | 0.455× | 0/24 |
| parse | numeric | mixed-256 | 64 | 0.987× | 0.987× | 0.692× | 0/24 |
| parse | numeric | f4-32 | 1024 | 1.005× | 1.003× | 0.360× | 0/24 |
| parse | numeric | scalar | 1024 | 1.001× | 1.006× | 0.454× | 0/24 |
| parse | numeric | empty | 1024 | 1.000× | 0.998× | 0.457× | 0/24 |
| parse | numeric | blob | 1024 | 1.002× | 0.992× | 0.557× | 0/24 |
| parse | numeric | suffix | 1024 | 0.978× | 0.988× | 0.322× | 0/24 |
| parse | numeric | suffix-wide | 1024 | 0.977× | 0.987× | 0.326× | 0/24 |
| parse | numeric | negative-first | 1024 | 0.994× | 0.995× | 0.512× | 0/24 |
| parse | bytes | s8-12 | 128 | 0.981× | 0.974× | 0.577× | 0/24 |
| parse | bytes | empty | 1024 | 0.999× | 0.994× | 0.496× | 0/24 |
| parse | bytes | single | 512 | 1.003× | 0.997× | 0.377× | 0/24 |
| parse | extras | unique1024 | 4 | 0.999× | 0.996× | 0.461× | 0/24 |
| parse | extras | pairs1024 | 4 | 0.990× | 0.989× | 0.453× | 0/24 |
| clone | numeric | f16-8 | 1024 | 1.008× | 0.998× | 0.553× | 0/24 |
| clone | numeric | scalar | 1024 | 1.012× | 1.003× | 0.487× | 0/24 |
| clone | numeric | empty | 1024 | 0.997× | 0.993× | 0.482× | 0/24 |
| clone | numeric | blob | 1024 | 0.991× | 0.977× | 0.597× | 0/24 |
| clone | numeric | small-long-pair | 1024 | 0.993× | 1.000× | 0.477× | 0/24 |
| clone | bytes | b1-8 | 512 | 0.997× | 1.000× | 0.275× | 0/24 |
| clone | bytes | b2-8 | 384 | 1.067× | 1.057× | 0.269× | 0/24 |
| clone | bytes | b4-8 | 256 | 1.026× | 1.021× | 0.257× | 0/24 |
| clone | bytes | b5-8 | 256 | 1.008× | 1.011× | 0.230× | 0/24 |
| clone | bytes | b8-8 | 192 | 1.015× | 1.010× | 0.368× | 0/24 |
| clone | bytes | b32-8 | 48 | 0.999× | 1.003× | 0.409× | 0/24 |
| clone | bytes | b256-8 | 8 | 1.007× | 1.004× | 0.718× | 0/24 |
| clone | bytes | b16-0 | 96 | 1.012× | 1.002× | 1.366× | 0/24 |
| clone | bytes | b1024-0 | 4 | 0.824× | 0.802× | 6.613× | 24/24 |
| clone | bytes | s1-12 | 384 | 1.007× | 1.002× | 0.269× | 0/24 |
| clone | bytes | s32-12 | 48 | 0.999× | 0.995× | 0.402× | 0/24 |
| clone | bytes | empty | 1024 | 0.994× | 0.996× | 0.399× | 0/24 |
| clone | bytes | single | 512 | 1.017× | 1.003× | 0.323× | 0/24 |
| clone | extras | unique256 | 8 | 1.008× | 1.023× | 0.224× | 0/24 |
| clone | extras | unique1024 | 4 | 1.015× | 1.006× | 0.220× | 0/24 |
| clone | extras | empty1024 | 4 | 0.860× | 0.855× | 6.975× | 24/24 |
| clone | extras | sentinel1024 | 4 | 1.019× | 1.025× | 0.222× | 0/24 |
| clone | extras | split1024 | 4 | 1.021× | 1.029× | 0.247× | 0/24 |
| clone | extras | long32 | 48 | 0.975× | 1.000× | 1.042× | 0/24 |
