# S03: bus-bit names in SDC object queries (issue B1 of the 0.3.0 report)

Brackets in `get_*` patterns are literal: `d[0]` is bit 0 of `d`, `d[*]` every
bit, `d[3:0]` a range. `d[0]` never matches a scalar port `d0`. A constraint
whose objects match nothing is SDC-E04 (strict) or SDC-W05 (lenient).
Also covers `remove_from_collection [all_inputs]` and `get_ports -filter`
(issue B2, supported since 0.4.0).
