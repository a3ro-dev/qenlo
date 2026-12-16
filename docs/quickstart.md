# Quickstart

Create a collection, add records, and search with a filter. Every example uses 3-dimensional vectors so you can read them; use your embedding model's dimension in practice.

A record is `(id, user_id, timestamp, vector)`. A filter selects live records by optional `user_id` and a timestamp range (start inclusive, end exclusive), and search ranks only those records.

Use the [official 1.0 binaries](https://github.com/a3ro-dev/qenlo/releases/tag/sdk-v1.0.0). Verify downloaded files against `SHA256SUMS`. The [license](https://github.com/a3ro-dev/qenlo/blob/main/LICENSE) allows free noncommercial use and private prototyping. Commercial use requires a signed agreement.

## Python

```bash
pip install qenlo==1.0.0
```

```python
from qenlo import Collection, Filter, Record

with Collection.memory(dimension=3) as db:
    db.add(Record(id=1, user_id=7, timestamp=10, vector=(1.0, 0.0, 0.0)))
    db.add(Record(id=2, user_id=7, timestamp=20, vector=(0.0, 1.0, 0.0)))
    response = db.search(query=(1.0, 0.0, 0.0), filter=Filter(user_id=7), k=5)
    print(response.results[0].id)
```

## TypeScript

```bash
npm install @a3ro.dev/qenlo@1.0.0
```

You can also install the 1.0 release archive directly from GitHub.

```bash
npm install https://github.com/a3ro-dev/qenlo/releases/download/sdk-v1.0.0/a3ro.dev-qenlo-1.0.0.tgz
```

```typescript
import { Collection } from "@a3ro.dev/qenlo";

using db = Collection.memory(3);
db.add({ id: 1n, userId: 7n, timestamp: 10n, vector: [1, 0, 0] });
const response = db.search([1, 0, 0], { userId: 7n }, 5);
console.log(response.results[0]?.id);
```

Both examples return record ID 1. The SDK closes the collection when it leaves scope.

## Next

- [Core concepts](concepts.md) for filters, exactness and the execution report.
- [Python](sdks/python.md), [TypeScript](sdks/typescript.md), [Go](sdks/go.md), [Kotlin](sdks/kotlin.md) and [Swift](sdks/swift.md) installation guides.
