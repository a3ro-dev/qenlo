/** Type-safe Node.js API for Qenlo. Importing it starts no network work. */
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import koffi from "koffi";

export interface RecordInput {
  readonly id: bigint;
  readonly userId: bigint;
  readonly timestamp: bigint;
  readonly vector: readonly number[];
}

export interface Filter {
  readonly userId?: bigint;
  readonly timestampLower?: bigint;
  readonly timestampUpper?: bigint;
}

export type ExecutionMode = "cpu" | "automatic" | "gpu-required";
export type GpuFilterMode = "cpu-mask" | "cpu-rows" | "gpu-predicate";

export interface CollectionOptions {
  readonly backend?: ExecutionMode;
  readonly gpuFilterMode?: GpuFilterMode;
  readonly gpuAllocationBudgetBytes?: bigint;
}

export interface SearchResult {
  readonly id: bigint;
  readonly distance: number;
}

export interface ExecutionReport {
  readonly operationId: bigint;
  readonly requestedBackend: string;
  readonly actualBackend: string;
  readonly algorithm: string;
  readonly filterExecution: string;
  readonly indexGeneration: bigint;
  readonly rebuilt: boolean;
  readonly routingReason: string | null;
  readonly fallbackReason: string | null;
  readonly totalDurationNs: bigint;
  readonly lockWaitNs: bigint;
  readonly eligibleRows: bigint | null;
  readonly uploadBytes: bigint | null;
  readonly readbackBytes: bigint | null;
  readonly allocationBytes: bigint | null;
  readonly dispatchCount: number | null;
  readonly candidates: bigint | null;
  readonly batchSize: number;
}

export interface SearchResponse {
  readonly results: readonly SearchResult[];
  readonly report: ExecutionReport;
}

export interface CollectionStats {
  readonly dimension: number;
  readonly rows: number;
  readonly liveRows: number;
  readonly generation: bigint;
  readonly preparedGeneration: bigint | null;
  readonly durableGeneration: bigint | null;
  readonly recoveredInterruptedWrite: boolean;
  readonly closed: boolean;
}

export class QenloError extends Error {
  override readonly name = "QenloError";
}

type Pointer = unknown;
type NativeSearch = {
  results: Array<{ id: string; distance: number }>;
  report: Record<string, unknown>;
};

const UINT64_MAX = 0xffff_ffff_ffff_ffffn;
const INT64_MIN = -(1n << 63n);
const INT64_MAX = (1n << 63n) - 1n;

function validateUint64(value: bigint, name: string): void {
  if (value < 0n || value > UINT64_MAX) throw new RangeError(`${name} must be an unsigned 64-bit integer`);
}

function validateInt64(value: bigint, name: string): void {
  if (value < INT64_MIN || value > INT64_MAX) throw new RangeError(`${name} must be a signed 64-bit integer`);
}

function libraryName(): string {
  switch (process.platform) {
    case "win32": return "qenlo_ffi.dll";
    case "darwin": return "libqenlo_ffi.dylib";
    default: return "libqenlo_ffi.so";
  }
}

function libraryPath(): string {
  if (process.env.QENLO_LIBRARY_PATH) return resolve(process.env.QENLO_LIBRARY_PATH);
  const here = dirname(fileURLToPath(import.meta.url));
  const candidates = [
    join(here, "..", "native", `${process.platform}-${process.arch}`, libraryName()),
    join(here, "..", "native", libraryName()),
    join(here, "..", "..", "..", "target", "release", libraryName()),
  ];
  const found = candidates.find(existsSync);
  if (!found) throw new QenloError(`Qenlo native library not found. Set QENLO_LIBRARY_PATH (${libraryName()}).`);
  return found;
}

const library = koffi.load(libraryPath());
const abi = library.func("uint32_t qenlo_abi_version(void)")();
if (abi !== 1) throw new Error(`Incompatible Qenlo ABI ${abi}, expected 1`);
const collectionNew = library.func("void *qenlo_collection_new_configured(size_t, uint32_t, uint32_t, uint64_t)") as (dimension: number, backend: number, filter: number, budget: bigint) => Pointer | null;
const collectionCreate = library.func("void *qenlo_collection_create_configured(const char *, size_t, uint32_t, uint32_t, uint64_t)") as (path: string, dimension: number, backend: number, filter: number, budget: bigint) => Pointer | null;
const collectionOpen = library.func("void *qenlo_collection_open_configured(const char *, size_t, uint32_t, uint32_t, uint64_t)") as (path: string, dimension: number, backend: number, filter: number, budget: bigint) => Pointer | null;
const collectionImportQn = library.func("void *qenlo_collection_import_qn_configured(const char *, size_t, uint32_t, uint32_t, uint64_t)") as (path: string, dimension: number, backend: number, filter: number, budget: bigint) => Pointer | null;
const nativeAdd = library.func("int32_t qenlo_add(void *, uint64_t, uint64_t, int64_t, const float *, size_t)") as (handle: Pointer, id: bigint, userId: bigint, timestamp: bigint, vector: Float32Array, length: number) => number;
const nativeAddBatch = library.func("int32_t qenlo_add_batch(void *, const uint64_t *, const uint64_t *, const int64_t *, const float *, size_t, size_t)") as (handle: Pointer, ids: BigUint64Array, users: BigUint64Array, timestamps: BigInt64Array, vectors: Float32Array, rows: number, dimension: number) => number;
const nativeDelete = library.func("int32_t qenlo_delete(void *, uint64_t)") as (handle: Pointer, id: bigint) => number;
const nativeDeleteBatch = library.func("int32_t qenlo_delete_batch(void *, const uint64_t *, size_t)") as (handle: Pointer, ids: BigUint64Array, rows: number) => number;
const nativeFlush = library.func("int32_t qenlo_flush(void *)") as (handle: Pointer) => number;
const nativeCompact = library.func("int32_t qenlo_compact(void *)") as (handle: Pointer) => number;
const nativeClose = library.func("int32_t qenlo_close(void *)") as (handle: Pointer) => number;
const nativeCollectionFree = library.func("void qenlo_collection_free(void *)") as (handle: Pointer) => void;
const nativeStringFree = library.func("void qenlo_string_free(void *)") as (value: Pointer) => void;
const QenloString = koffi.disposable("QenloString", "str", nativeStringFree);
const nativeSearch = library.func("qenlo_search", QenloString, ["void *", "const float *", "size_t", "bool", "uint64_t", "bool", "int64_t", "bool", "int64_t", "size_t"]) as (handle: Pointer, query: Float32Array, length: number, hasUser: boolean, user: bigint, hasLower: boolean, lower: bigint, hasUpper: boolean, upper: bigint, k: number) => string | null;
const nativeStats = library.func("qenlo_stats", QenloString, ["void *"]) as (handle: Pointer) => string | null;
const nativeExportQn = library.func("int32_t qenlo_export_qn(void *, const char *)") as (handle: Pointer, path: string) => number;
const nativeLastError = library.func("qenlo_last_error", QenloString, []) as () => string | null;

function takeString(value: string | null): string {
  if (value === null) throw new QenloError(lastError());
  return value;
}

function lastError(): string {
  return nativeLastError() ?? "unknown Qenlo native error";
}

function optionalBigInt(value: unknown): bigint | null {
  return value === null ? null : BigInt(value as string);
}

function parseReport(value: Record<string, unknown>): ExecutionReport {
  return {
    operationId: BigInt(value.operation_id as string),
    requestedBackend: value.requested_backend as string,
    actualBackend: value.actual_backend as string,
    algorithm: value.algorithm as string,
    filterExecution: value.filter_execution as string,
    indexGeneration: BigInt(value.index_generation as string),
    rebuilt: value.rebuilt as boolean,
    routingReason: value.routing_reason as string | null,
    fallbackReason: value.fallback_reason as string | null,
    totalDurationNs: BigInt(value.total_duration_ns as string),
    lockWaitNs: BigInt(value.lock_wait_ns as string),
    eligibleRows: optionalBigInt(value.eligible_rows),
    uploadBytes: optionalBigInt(value.upload_bytes),
    readbackBytes: optionalBigInt(value.readback_bytes),
    allocationBytes: optionalBigInt(value.allocation_bytes),
    dispatchCount: value.dispatch_count as number | null,
    candidates: optionalBigInt(value.candidates),
    batchSize: value.batch_size as number,
  };
}

// Fallback cleanup for a handle whose owning Collection was garbage collected without close():
// frees the native allocation so a durable collection's OS lock isn't held for the process lifetime.
// The held value is the raw handle only, never the Collection, so it can't keep it alive.
const collectionFinalizer = new FinalizationRegistry<Pointer>((handle) => {
  nativeCollectionFree(handle);
});

export class Collection implements Disposable {
  readonly dimension: number;
  #handle: Pointer | null;

  private constructor(handle: Pointer | null, dimension: number) {
    if (handle === null) throw new QenloError(lastError());
    this.#handle = handle;
    this.dimension = dimension;
    collectionFinalizer.register(this, handle, this);
  }

  static memory(dimension: number, options: CollectionOptions = {}): Collection {
    const [backend, filter, budget] = Collection.config(dimension, options);
    return new Collection(collectionNew(dimension, backend, filter, budget), dimension);
  }

  static create(path: string, dimension: number, options: CollectionOptions = {}): Collection {
    const [backend, filter, budget] = Collection.config(dimension, options);
    return new Collection(collectionCreate(path, dimension, backend, filter, budget), dimension);
  }

  static open(path: string, dimension: number, options: CollectionOptions = {}): Collection {
    const [backend, filter, budget] = Collection.config(dimension, options);
    return new Collection(collectionOpen(path, dimension, backend, filter, budget), dimension);
  }

  static importQn(path: string, dimension: number, options: CollectionOptions = {}): Collection {
    const [backend, filter, budget] = Collection.config(dimension, options);
    return new Collection(collectionImportQn(path, dimension, backend, filter, budget), dimension);
  }

  private static validateDimension(dimension: number): void {
    if (!Number.isSafeInteger(dimension) || dimension <= 0) throw new RangeError("dimension must be a positive safe integer");
  }

  private static config(dimension: number, options: CollectionOptions): [number, number, bigint] {
    Collection.validateDimension(dimension);
    const backends: Record<ExecutionMode, number> = { cpu: 0, automatic: 1, "gpu-required": 2 };
    const filters: Record<GpuFilterMode, number> = { "cpu-mask": 0, "cpu-rows": 1, "gpu-predicate": 2 };
    const backend = backends[options.backend ?? "cpu"];
    const filter = filters[options.gpuFilterMode ?? "gpu-predicate"];
    const budget = options.gpuAllocationBudgetBytes ?? 512n * 1024n * 1024n;
    if (backend === undefined) throw new RangeError(`unknown backend: ${String(options.backend)}`);
    if (filter === undefined) throw new RangeError(`unknown GPU filter mode: ${String(options.gpuFilterMode)}`);
    if (budget <= 0n || budget > 0xffff_ffff_ffff_ffffn) throw new RangeError("gpuAllocationBudgetBytes must be a positive uint64");
    return [backend, filter, budget];
  }

  #openHandle(): Pointer {
    if (this.#handle === null) throw new QenloError("collection is closed");
    return this.#handle;
  }

  #vector(vector: readonly number[]): Float32Array {
    if (vector.length !== this.dimension) throw new RangeError(`expected vector dimension ${this.dimension}, got ${vector.length}`);
    return Float32Array.from(vector);
  }

  #check(status: number): void {
    if (status !== 0) throw new QenloError(lastError());
  }

  add(record: RecordInput): void {
    validateUint64(record.id, "id");
    validateUint64(record.userId, "userId");
    validateInt64(record.timestamp, "timestamp");
    const vector = this.#vector(record.vector);
    this.#check(nativeAdd(this.#openHandle(), record.id, record.userId, record.timestamp, vector, vector.length));
  }

  addBatch(records: readonly RecordInput[]): void {
    if (records.length === 0) return;
    const ids = new BigUint64Array(records.length);
    const users = new BigUint64Array(records.length);
    const timestamps = new BigInt64Array(records.length);
    const vectors = new Float32Array(records.length * this.dimension);
    records.forEach((record, row) => {
      validateUint64(record.id, "id");
      validateUint64(record.userId, "userId");
      validateInt64(record.timestamp, "timestamp");
      ids[row] = record.id;
      users[row] = record.userId;
      timestamps[row] = record.timestamp;
      vectors.set(this.#vector(record.vector), row * this.dimension);
    });
    this.#check(nativeAddBatch(this.#openHandle(), ids, users, timestamps, vectors, records.length, this.dimension));
  }

  delete(id: bigint): void {
    validateUint64(id, "id");
    this.#check(nativeDelete(this.#openHandle(), id));
  }

  deleteBatch(ids: readonly bigint[]): void {
    if (ids.length === 0) return;
    ids.forEach((id) => validateUint64(id, "id"));
    const native = BigUint64Array.from(ids);
    this.#check(nativeDeleteBatch(this.#openHandle(), native, ids.length));
  }

  search(query: readonly number[], filter: Filter = {}, k = 10): SearchResponse {
    if (!Number.isSafeInteger(k) || k < 1 || k > 64) throw new RangeError("k must be in 1..=64");
    if (filter.userId !== undefined) validateUint64(filter.userId, "userId");
    if (filter.timestampLower !== undefined) validateInt64(filter.timestampLower, "timestampLower");
    if (filter.timestampUpper !== undefined) validateInt64(filter.timestampUpper, "timestampUpper");
    const vector = this.#vector(query);
    const value = JSON.parse(takeString(nativeSearch(
      this.#openHandle(), vector, vector.length,
      filter.userId !== undefined, filter.userId ?? 0n,
      filter.timestampLower !== undefined, filter.timestampLower ?? 0n,
      filter.timestampUpper !== undefined, filter.timestampUpper ?? 0n, k,
    ))) as NativeSearch;
    return {
      results: value.results.map((hit) => ({ id: BigInt(hit.id), distance: hit.distance })),
      report: parseReport(value.report),
    };
  }

  stats(): CollectionStats {
    const value = JSON.parse(takeString(nativeStats(this.#openHandle()))) as Record<string, unknown>;
    return {
      dimension: value.dimension as number,
      rows: value.rows as number,
      liveRows: value.live_rows as number,
      generation: BigInt(value.generation as string),
      preparedGeneration: optionalBigInt(value.prepared_generation),
      durableGeneration: optionalBigInt(value.durable_generation),
      recoveredInterruptedWrite: value.recovered_interrupted_write as boolean,
      closed: value.closed as boolean,
    };
  }

  flush(): void { this.#check(nativeFlush(this.#openHandle())); }
  compact(): void { this.#check(nativeCompact(this.#openHandle())); }

  exportQn(path: string): void { this.#check(nativeExportQn(this.#openHandle(), path)); }

  close(): void {
    if (this.#handle !== null) {
      const handle = this.#handle;
      this.#handle = null;
      collectionFinalizer.unregister(this);
      // Read the close error before freeing: free closes again and resets the native error.
      try {
        this.#check(nativeClose(handle));
      } finally {
        nativeCollectionFree(handle);
      }
    }
  }

  [Symbol.dispose](): void { this.close(); }
}
