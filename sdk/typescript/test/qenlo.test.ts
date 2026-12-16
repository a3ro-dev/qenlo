import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { Collection, QenloError, type RecordInput } from "../src/index.js";

const records: readonly RecordInput[] = [
  { id: 9n, userId: 7n, timestamp: -5n, vector: [1, 0, 0] },
  { id: 2n, userId: 7n, timestamp: 0n, vector: [2, 0, 0] },
  { id: 4n, userId: 8n, timestamp: 10n, vector: [0, 1, 0] },
  { id: 6n, userId: 7n, timestamp: 20n, vector: [0, 0, 1] },
];

test("typed filters, deterministic ordering, and execution report", () => {
  using db = Collection.memory(3);
  db.addBatch(records);
  const response = db.search([1, 0, 0], { userId: 7n, timestampLower: -5n, timestampUpper: 20n });
  assert.deepEqual(response.results.map((hit) => hit.id), [2n, 9n]);
  assert.equal(response.report.actualBackend, "Cpu");
  assert.equal(response.report.algorithm, "Exact");
  assert(response.report.operationId > 0n);
  assert.equal(db.stats().liveRows, 4);
});

test("atomic batches and non-reusable IDs", () => {
  using db = Collection.memory(3);
  db.add(records[0]!);
  assert.throws(() => db.addBatch([records[1]!, records[0]!]), QenloError);
  assert.equal(db.stats().rows, 1);
  db.delete(9n);
  assert.throws(() => db.add(records[0]!), QenloError);
});

test("rejects out-of-range bigint metadata before typed-array wrapping", () => {
  using db = Collection.memory(3);
  assert.throws(
    () => db.addBatch([{ ...records[0]!, timestamp: 1n << 63n }]),
    { name: "RangeError", message: "timestamp must be a signed 64-bit integer" },
  );
  assert.equal(db.stats().rows, 0);
  assert.throws(
    () => db.addBatch([{ ...records[0]!, id: -1n }]),
    { name: "RangeError", message: "id must be an unsigned 64-bit integer" },
  );
  assert.equal(db.stats().rows, 0);
});

test("durable reopen", () => {
  const root = mkdtempSync(join(tmpdir(), "qenlo-ts-"));
  const path = join(root, "vectors.qenlo");
  try {
    {
      using db = Collection.create(path, 3);
      db.addBatch(records);
      db.deleteBatch([2n, 4n]);
      db.flush();
      db.compact();
    }
    using db = Collection.open(path, 3);
    assert.equal(db.stats().rows, 2);
    assert.equal(db.stats().liveRows, 2);
    assert.deepEqual(db.search([1, 0, 0]).results.map((hit) => hit.id), [9n, 6n]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("portable .qn round trip", () => {
  const root = mkdtempSync(join(tmpdir(), "qenlo-ts-qn-"));
  const path = join(root, "vectors.qn");
  try {
    {
      using db = Collection.memory(3);
      db.addBatch(records);
      db.delete(9n);
      db.exportQn(path);
      assert.throws(() => db.exportQn(path), QenloError);
    }
    using imported = Collection.importQn(path, 3);
    assert.equal(imported.stats().generation, 5n);
    assert.deepEqual(imported.search([1, 0, 0]).results.map((hit) => hit.id), [2n, 4n, 6n]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("finalizer releases a leaked durable handle's OS lock", async () => {
  const root = mkdtempSync(join(tmpdir(), "qenlo-ts-gc-"));
  const path = join(root, "vectors.qenlo");
  try {
    (() => {
      // No reference escapes this scope, so the Collection becomes unreachable
      // once this call returns and never has close() called on it.
      Collection.create(path, 3);
    })();

    setFlagsFromString("--expose-gc");
    const gc = runInNewContext("gc") as () => void;

    let opened: Collection | undefined;
    for (let attempt = 0; attempt < 20 && !opened; attempt++) {
      gc();
      // Finalizer callbacks run asynchronously; give the event loop a few turns.
      await new Promise((resolve) => setImmediate(resolve));
      try {
        opened = Collection.open(path, 3);
      } catch {
        // The native OS lock has not been released yet; retry after another GC pass.
      }
    }

    assert.notEqual(opened, undefined, "expected the leaked handle's finalizer to release the OS lock");
    opened!.close();
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("validation and lifecycle failures are typed", () => {
  assert.throws(() => Collection.memory(3, { backend: "invalid" as "cpu" }), RangeError);
  assert.throws(() => Collection.memory(3, { gpuFilterMode: "invalid" as "gpu-predicate" }), RangeError);
  assert.throws(() => Collection.memory(3, { gpuAllocationBudgetBytes: 0n }), RangeError);
  const db = Collection.memory(3);
  assert.throws(() => db.add({ id: 1n, userId: 1n, timestamp: 0n, vector: [1] }), RangeError);
  assert.throws(() => db.search([1, 0, 0], {}, 0), RangeError);
  assert.throws(() => db.add({ id: 1n, userId: 1n, timestamp: 0n, vector: [0, 0, 0] }), QenloError);
  db.close();
  db.close();
  assert.throws(() => db.stats(), QenloError);
});
