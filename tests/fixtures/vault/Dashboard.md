---
title: Dashboard
---
# Dashboard

```base
filters:
  and:
    - file.hasTag("rust")
views:
  - type: table
    name: Rust notes
    order: [file.name, tags]
```

End.
