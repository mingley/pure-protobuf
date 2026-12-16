# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | f3-256 | 384 | 0.988× | 0.983× | 0.448× | 0/24 |
| parse | numeric | f2-1 | 1024 | 0.979× | 0.988× | 0.378× | 0/24 |
| parse | numeric | f5-16 | 1024 | 0.983× | 0.994× | 0.365× | 0/24 |
| parse | numeric | mixed-1 | 384 | 0.985× | 0.989× | 0.317× | 0/24 |
| parse | numeric | scalar | 1024 | 0.983× | 0.997× | 0.451× | 0/24 |
| parse | numeric | empty | 1024 | 1.008× | 1.001× | 0.461× | 0/24 |
| parse | numeric | blob | 1024 | 0.988× | 1.001× | 0.545× | 0/24 |
| parse | numeric | varint | 512 | 0.984× | 0.990× | 1.246× | 0/24 |
| parse | numeric | negative-first | 1024 | 0.990× | 0.979× | 0.499× | 0/24 |
| parse | numeric | long-pair | 1024 | 0.983× | 0.990× | 0.419× | 0/24 |
| parse | bytes | b1-8 | 512 | 1.000× | 1.018× | 0.309× | 0/24 |
| parse | bytes | b2-8 | 384 | 1.002× | 0.999× | 0.319× | 0/24 |
| parse | bytes | b4-8 | 256 | 0.992× | 0.998× | 0.321× | 0/24 |
| parse | bytes | b5-8 | 256 | 0.986× | 0.982× | 0.302× | 0/24 |
| parse | bytes | b256-8 | 8 | 1.009× | 1.021× | 1.157× | 0/24 |
| parse | bytes | s8-12 | 128 | 0.987× | 0.991× | 0.577× | 0/24 |
| parse | bytes | s32-12 | 48 | 0.987× | 0.979× | 0.557× | 0/24 |
| parse | bytes | empty | 1024 | 0.998× | 1.007× | 0.481× | 0/24 |
| parse | bytes | single | 512 | 1.018× | 1.031× | 0.376× | 0/24 |
| parse | extras | unique1024 | 4 | 1.019× | 1.014× | 0.451× | 0/24 |
| clone | numeric | f3-256 | 384 | 0.998× | 0.989× | 5.224× | 24/24 |
| clone | numeric | mixed-256 | 64 | 1.013× | 1.013× | 4.726× | 24/24 |
| clone | numeric | f6-1 | 1024 | 1.001× | 0.996× | 0.387× | 0/24 |
| clone | numeric | scalar | 1024 | 0.995× | 0.995× | 0.474× | 0/24 |
| clone | numeric | empty | 1024 | 1.000× | 1.003× | 0.473× | 0/24 |
| clone | numeric | blob | 1024 | 0.987× | 0.995× | 0.586× | 0/24 |
| clone | bytes | b1-8 | 512 | 1.000× | 0.991× | 0.271× | 0/24 |
| clone | bytes | b2-8 | 384 | 0.999× | 0.997× | 0.267× | 0/24 |
| clone | bytes | b4-8 | 256 | 0.996× | 1.003× | 0.263× | 0/24 |
| clone | bytes | b8-8 | 192 | 0.992× | 0.988× | 0.355× | 0/24 |
| clone | bytes | b16-8 | 96 | 0.991× | 1.005× | 0.379× | 0/24 |
| clone | bytes | b1024-8 | 4 | 0.992× | 0.982× | 2.053× | 23/24 |
| clone | bytes | b16-0 | 96 | 1.001× | 1.025× | 1.315× | 1/24 |
| clone | bytes | b1024-0 | 4 | 1.028× | 0.983× | 8.275× | 24/24 |
| clone | bytes | b1-512 | 384 | 1.019× | 1.012× | 0.375× | 0/24 |
| clone | bytes | b32-512 | 48 | 1.006× | 1.013× | 1.016× | 0/24 |
| clone | bytes | s1-12 | 384 | 1.009× | 0.995× | 0.264× | 0/24 |
| clone | bytes | s8-12 | 128 | 0.986× | 0.984× | 0.420× | 0/24 |
| clone | bytes | labels8 | 96 | 0.998× | 0.983× | 0.351× | 0/24 |
| clone | bytes | labels32 | 24 | 1.008× | 1.000× | 0.376× | 0/24 |
| clone | bytes | empty | 1024 | 1.003× | 1.009× | 0.391× | 0/24 |
| clone | bytes | single | 512 | 1.003× | 1.002× | 0.309× | 0/24 |
| clone | extras | unique8 | 192 | 0.987× | 0.996× | 0.357× | 0/24 |
| clone | extras | unique1024 | 4 | 1.001× | 1.000× | 0.184× | 0/24 |
| clone | extras | pairs1024 | 4 | 1.001× | 1.000× | 0.185× | 0/24 |
| clone | extras | same1024 | 4 | 0.990× | 0.984× | 2.047× | 24/24 |
| clone | extras | split1024 | 4 | 0.991× | 0.992× | 0.207× | 0/24 |
