
### Batch

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 8/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.30× alternate8 (upb) |
| clone_scan | 11/22 | 22/22 | 21/22 | 22/22 | 19/22 | 0.99× single4096 (upb-fast) |
| encode | 10/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.25× interleaved1024 (upb-fast) |
| parse | 13/22 | 20/22 | 18/22 | 21/22 | 11/22 | 0.48× alternate8 (upb-fast) |
| parse_edit | 17/18 | 14/18 | 13/18 | 15/18 | 9/18 | 0.31× unique1 (upb) |
| parse_scan | 14/22 | 17/22 | 17/22 | 22/22 | 10/22 | 0.52× alternate8 (upb-fast) |
| scan | 13/22 | 16/22 | 14/22 | 22/22 | 9/22 | 0.22× empty (upb-fast) |

### Mixed records

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.60× request_tiny (upb-fast) |
| clone_eq | 3/10 | 7/10 | 6/10 | 10/10 | 3/10 | 0.80× response_tiny (upb-fast) |
| clone_read | 3/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.67× request_tiny (upb-fast) |
| clone_tree | 6/10 | 5/10 | 3/10 | 10/10 | 2/10 | 0.57× gm2_typical (upb-fast) |
| clone_view | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.33× request_tiny (upb-fast) |
| encode | 7/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.37× request_tiny (upb) |
| encode_tree | 1/10 | 10/10 | 10/10 | 10/10 | 7/10 | 1.09× request_typical (upb) |
| forward | 7/10 | 10/10 | 10/10 | 10/10 | 8/10 | 1.12× request_tiny (upb) |
| parse | 5/10 | 10/10 | 10/10 | 10/10 | 4/10 | 1.21× request_tiny (upb) |
| parse_eq | 7/10 | 3/10 | 3/10 | 10/10 | 1/10 | 0.53× gm2_typical (upb-fast) |
| parse_read | 4/10 | 8/10 | 8/10 | 10/10 | 2/10 | 0.77× request_tiny (upb) |
| parse_tree | 5/10 | 0/10 | 0/10 | 1/10 | 0/10 | 0.26× gm2_typical (upb-fast) |
| parse_view | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.98× request_tiny (upb) |
