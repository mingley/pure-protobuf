# Longer controls

Four times the batch size, all 24 orders. Ratios above one favor pbrs.
The main [table](table.md) uses only the original batch sizes.

| Operation | Suite | Input | Batch | Prior / new CPU | Repeat / new CPU | C / new CPU | ≥1.5× C |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| parse | numeric | scalar | 1024 | 1.024× | 1.030× | 0.460× | 0/24 |
| parse | numeric | empty | 1024 | 0.999× | 1.009× | 0.465× | 0/24 |
| parse | numeric | blob | 1024 | 1.017× | 1.024× | 0.565× | 0/24 |
| parse | bytes | b2-8 | 384 | 0.990× | 0.992× | 0.320× | 0/24 |
| parse | bytes | b4-8 | 256 | 0.996× | 0.994× | 0.321× | 0/24 |
| parse | bytes | b32-8 | 48 | 1.011× | 1.013× | 0.511× | 0/24 |
| parse | bytes | b256-8 | 8 | 1.009× | 1.011× | 1.168× | 0/24 |
| parse | bytes | labels1 | 256 | 1.007× | 1.009× | 0.289× | 0/24 |
| parse | bytes | empty | 1024 | 1.016× | 1.011× | 0.491× | 0/24 |
| parse | bytes | single | 512 | 1.018× | 1.018× | 0.377× | 0/24 |
| parse | extras | unique1024 | 4 | 1.006× | 1.009× | 0.449× | 0/24 |
| clone | numeric | mixed-256 | 64 | 1.000× | 1.011× | 4.658× | 24/24 |
| clone | numeric | scalar | 1024 | 1.027× | 1.025× | 0.485× | 0/24 |
| clone | numeric | empty | 1024 | 1.019× | 1.022× | 0.488× | 0/24 |
| clone | numeric | blob | 1024 | 1.043× | 1.034× | 0.605× | 0/24 |
| clone | bytes | b8-8 | 192 | 0.980× | 0.978× | 0.352× | 0/24 |
| clone | bytes | b1024-8 | 4 | 1.001× | 1.005× | 2.084× | 23/24 |
| clone | bytes | empty | 1024 | 1.035× | 1.038× | 0.400× | 0/24 |
| clone | bytes | single | 512 | 1.035× | 1.020× | 0.320× | 0/24 |
| clone | extras | unique1024 | 4 | 1.188× | 1.180× | 0.217× | 0/24 |
| clone | extras | empty1024 | 4 | 0.984× | 1.047× | 8.231× | 24/24 |
| clone | extras | same1024 | 4 | 0.986× | 0.987× | 2.027× | 24/24 |
| clone | extras | draw16 | 4 | 0.995× | 0.996× | 1.988× | 24/24 |
