# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f3-256 | 384 | 0.983× | 0.972× | 0.443× | 0/24 |
| parse | numeric | f2-8 | 1024 | 0.999× | 1.014× | 0.374× | 0/24 |
| parse | numeric | scalar | 1024 | 0.999× | 1.012× | 0.453× | 0/24 |
| parse | numeric | empty | 1024 | 0.996× | 1.001× | 0.459× | 0/24 |
| parse | numeric | blob | 1024 | 0.996× | 1.011× | 0.564× | 0/24 |
| parse | numeric | varint | 512 | 0.993× | 1.002× | 1.268× | 0/24 |
| parse | numeric | small-long-pair | 1024 | 1.003× | 1.006× | 0.436× | 0/24 |
| parse | bytes | b1-8 | 512 | 1.009× | 1.001× | 0.314× | 0/24 |
| parse | bytes | b256-8 | 8 | 1.021× | 1.012× | 1.240× | 0/24 |
| parse | bytes | b16-0 | 96 | 1.008× | 1.001× | 1.697× | 23/24 |
| parse | bytes | b1-512 | 384 | 0.999× | 1.001× | 0.416× | 0/24 |
| parse | bytes | s1-12 | 384 | 0.993× | 1.023× | 0.337× | 0/24 |
| parse | bytes | s8-12 | 128 | 0.993× | 1.017× | 0.585× | 0/24 |
| parse | bytes | labels8 | 96 | 0.990× | 0.988× | 0.538× | 0/24 |
| parse | bytes | empty | 1024 | 1.005× | 0.991× | 0.495× | 0/24 |
| parse | bytes | single | 512 | 1.015× | 1.021× | 0.385× | 0/24 |
| parse | extras | unique8 | 192 | 1.016× | 1.011× | 0.551× | 0/24 |
| parse | extras | unique256 | 8 | 1.005× | 1.021× | 0.465× | 0/24 |
| parse | extras | unique1024 | 4 | 1.017× | 1.015× | 0.463× | 0/24 |
| parse | extras | pairs1024 | 4 | 1.004× | 0.988× | 0.455× | 0/24 |
| parse | extras | same1024 | 4 | 0.996× | 1.003× | 2.163× | 24/24 |
| parse | extras | draw16 | 4 | 1.004× | 0.991× | 2.128× | 23/24 |
| parse | extras | labels16 | 4 | 1.009× | 0.994× | 3.834× | 24/24 |
| clone | numeric | f2-256 | 384 | 0.992× | 1.000× | 3.616× | 23/24 |
| clone | numeric | f3-256 | 384 | 1.001× | 1.005× | 5.267× | 24/24 |
| clone | numeric | f4-32 | 1024 | 0.979× | 0.976× | 1.019× | 0/24 |
| clone | numeric | scalar | 1024 | 0.997× | 0.998× | 0.482× | 0/24 |
| clone | numeric | empty | 1024 | 0.991× | 1.008× | 0.485× | 0/24 |
| clone | numeric | blob | 1024 | 0.982× | 0.988× | 0.597× | 0/24 |
| clone | numeric | negative-first | 1024 | 1.003× | 1.005× | 0.739× | 0/24 |
| clone | bytes | b16-8 | 96 | 0.995× | 0.985× | 0.386× | 0/24 |
| clone | bytes | b256-8 | 8 | 1.010× | 1.007× | 0.722× | 0/24 |
| clone | bytes | b1024-8 | 4 | 1.035× | 0.993× | 2.051× | 23/24 |
| clone | bytes | b1024-0 | 4 | 1.171× | 1.194× | 8.159× | 24/24 |
| clone | bytes | labels8 | 96 | 1.016× | 1.015× | 0.367× | 0/24 |
| clone | bytes | labels32 | 24 | 0.997× | 0.990× | 0.386× | 0/24 |
| clone | bytes | empty | 1024 | 1.004× | 1.004× | 0.399× | 1/24 |
| clone | bytes | single | 512 | 1.000× | 0.999× | 0.320× | 0/24 |
| clone | extras | unique1024 | 4 | 1.087× | 1.087× | 0.240× | 0/24 |
| clone | extras | empty1024 | 4 | 1.176× | 1.166× | 8.136× | 24/24 |
| clone | extras | draw32 | 4 | 0.980× | 0.990× | 1.661× | 24/24 |
