//! Portable canonical storage and exact filtered vector search for Qenlo.

mod int8;

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};
use std::fmt;
use std::ops::Bound;

/// Inclusive-lower, exclusive-upper timestamp range.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TimestampRange {
    pub lower: Option<i64>,
    pub upper: Option<i64>,
}

impl TimestampRange {
    pub const ALL: Self = Self {
        lower: None,
        upper: None,
    };

    pub const fn new(lower: Option<i64>, upper: Option<i64>) -> Self {
        Self { lower, upper }
    }

    fn contains(self, timestamp: i64) -> bool {
        self.lower.is_none_or(|lower| timestamp >= lower)
            && self.upper.is_none_or(|upper| timestamp < upper)
    }

    pub const fn is_empty(self) -> bool {
        matches!((self.lower, self.upper), (Some(lower), Some(upper)) if lower >= upper)
    }
}

/// The prototype's fixed metadata predicate: all supplied clauses are joined by AND.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Predicate {
    pub user_id: Option<u64>,
    pub timestamp: TimestampRange,
}

impl Predicate {
    pub const ALL: Self = Self {
        user_id: None,
        timestamp: TimestampRange::ALL,
    };

    pub const fn new(user_id: Option<u64>, timestamp: TimestampRange) -> Self {
        Self { user_id, timestamp }
    }
}

/// A canonical row. Vectors are finite, non-zero, and unit-normalized.
#[derive(Clone, Debug)]
pub struct Record {
    id: u64,
    user_id: u64,
    timestamp: i64,
    vector: Vec<f32>,
    live: bool,
}

impl Record {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn user_id(&self) -> u64 {
        self.user_id
    }

    pub fn timestamp(&self) -> i64 {
        self.timestamp
    }

    pub fn vector(&self) -> &[f32] {
        &self.vector
    }

    pub fn is_live(&self) -> bool {
        self.live
    }
}

/// A borrowed view of one canonical row. Vectors live in one contiguous store buffer.
#[derive(Clone, Copy, Debug)]
pub struct RecordRef<'a> {
    id: u64,
    user_id: u64,
    timestamp: i64,
    vector: &'a [f32],
    live: bool,
}

impl RecordRef<'_> {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn user_id(&self) -> u64 {
        self.user_id
    }

    pub fn timestamp(&self) -> i64 {
        self.timestamp
    }

    pub fn vector(&self) -> &[f32] {
        self.vector
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Copy this row out of the store.
    pub fn to_record(&self) -> Record {
        Record {
            id: self.id,
            user_id: self.user_id,
            timestamp: self.timestamp,
            vector: self.vector.to_vec(),
            live: self.live,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct RowMeta {
    id: u64,
    user_id: u64,
    timestamp: i64,
    live: bool,
}

/// Eight f32 values on a 32-byte boundary, so AVX2 loads never split a cache line.
#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, Default)]
struct Lane([f32; LANE]);

const LANE: usize = 8;

/// Rows per vector chunk. Small under test so every test crosses chunk edges.
const CHUNK_ROWS: usize = if cfg!(all(test, not(qenlo_probe))) {
    8
} else {
    1024
};
/// Int8 code rows are zero-padded to whole 16-byte AVX2 loads.
const CODE_ALIGN: usize = 16;

#[derive(Clone, Debug, Default)]
struct Chunk {
    vectors: Vec<Lane>,
    codes: Vec<i8>,
    /// The same codes row-major, for scans whose eligible rows are too sparse for whole blocks.
    row_codes: Vec<i8>,
    scales: Vec<CodeScale>,
}

/// Per-row int8 scale and an upward-rounded L1 norm of the canonical row, for the error bound.
#[derive(Clone, Copy, Debug, Default)]
struct CodeScale {
    scale: f32,
    l1: f32,
    /// Sum of the row's codes, for kernels that bias the query to unsigned bytes.
    sum: i32,
}

/// Append int8 codes for a unit vector: `x_i = scale * code_i + e_i` with `|e_i| <= scale / 2`
/// (plus f64 rounding, which the scan's bound pads for). Codes are zero-padded to `stride`.
fn quantize_into(vector: &[f32], stride: usize, codes: &mut Vec<i8>) -> CodeScale {
    let maximum = vector
        .iter()
        .fold(0.0f32, |max, value| max.max(value.abs()));
    // Unit vectors have a component of at least 1/sqrt(D), so the scale is positive and
    // |value / scale| <= 127 * (1 + 2^-24), which rounds to 127 at most.
    let scale = maximum / 127.0;
    // Round to nearest (ties to even) by the 1.5 * 2^52 trick: |value / scale| <= 127 here, and
    // this compiles to vector adds where `f64::round` is a scalar libm call per component. Any
    // nearest rounding keeps |value - code * scale| <= scale / 2, which the int8 bound assumes.
    const ROUND: f64 = 6_755_399_441_055_744.0;
    let divisor = f64::from(scale);
    codes.extend(
        vector
            .iter()
            .map(|&value| ((f64::from(value) / divisor + ROUND) - ROUND) as i8),
    );
    codes.resize(codes.len() + stride - vector.len(), 0);
    let l1 = vector
        .iter()
        .map(|&value| f64::from(value).abs())
        .sum::<f64>();
    let tail = codes.len() - stride;
    // Only int8 kernels read the sum, and they never run above INT8_MAX_DIMENSION, where the sum
    // could overflow i32.
    let sum = if vector.len() <= INT8_MAX_DIMENSION {
        codes[tail..].iter().map(|&code| i32::from(code)).sum()
    } else {
        0
    };
    CodeScale {
        scale,
        l1: (l1 as f32).next_up(),
        sum,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchHit {
    pub id: u64,
    pub distance: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchOutput {
    pub hits: Vec<SearchHit>,
    pub evaluated_rows: usize,
}

/// Disposable symmetric scalar quantization for ANN candidate generation.
/// Canonical vectors remain FP32 and should re-rank final candidates.
#[derive(Clone, Debug, PartialEq)]
pub struct Sq8Vector {
    codes: Vec<i8>,
    scale: f32,
}

impl Sq8Vector {
    pub fn quantize(vector: &[f32]) -> Result<Self, Error> {
        if vector.is_empty() {
            return Err(Error::ZeroDimension);
        }
        if vector.iter().any(|value| !value.is_finite()) {
            return Err(Error::NonFiniteVector);
        }
        let maximum = vector
            .iter()
            .map(|value| value.abs())
            .fold(0.0f32, f32::max);
        if maximum == 0.0 {
            return Err(Error::ZeroNormVector);
        }
        let scale = maximum / 127.0;
        Ok(Self {
            codes: vector
                .iter()
                .map(|value| (value / scale).round().clamp(-127.0, 127.0) as i8)
                .collect(),
            scale,
        })
    }

    pub fn dimension(&self) -> usize {
        self.codes.len()
    }

    pub fn approximate_dot(&self, query: &[f32]) -> Result<f32, Error> {
        if query.len() != self.codes.len() {
            return Err(Error::DimensionMismatch {
                expected: self.codes.len(),
                actual: query.len(),
            });
        }
        if query.iter().any(|value| !value.is_finite()) {
            return Err(Error::NonFiniteVector);
        }
        Ok(self
            .codes
            .iter()
            .zip(query)
            .map(|(&code, &value)| f32::from(code) * self.scale * value)
            .sum())
    }

    pub fn bytes(&self) -> usize {
        self.codes.len() + std::mem::size_of::<f32>()
    }
}

/// One borrowed canonical mutation for atomic storage/WAL integration.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum Mutation<'a> {
    Add {
        id: u64,
        user_id: u64,
        timestamp: i64,
        vector: &'a [f32],
    },
    Delete(u64),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    ZeroDimension,
    DimensionMismatch { expected: usize, actual: usize },
    NonFiniteVector,
    ZeroNormVector,
    NonUnitStoredVector,
    DuplicateId(u64),
    UnknownId(u64),
    AlreadyDeleted(u64),
    InvalidK(usize),
    InvalidEligibleRow(u32),
    CapacityExceeded,
    GenerationExhausted,
    StalePreparedBatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDimension => write!(f, "vector dimension must be non-zero"),
            Self::DimensionMismatch { expected, actual } => {
                write!(
                    f,
                    "vector dimension mismatch: expected {expected}, got {actual}"
                )
            }
            Self::NonFiniteVector => write!(f, "vectors must contain only finite values"),
            Self::ZeroNormVector => write!(f, "vectors must have a non-zero finite norm"),
            Self::NonUnitStoredVector => write!(f, "stored vectors must be unit-normalized"),
            Self::DuplicateId(id) => write!(f, "record ID {id} already exists"),
            Self::UnknownId(id) => write!(f, "record ID {id} does not exist"),
            Self::AlreadyDeleted(id) => write!(f, "record ID {id} is already deleted"),
            Self::InvalidK(k) => write!(f, "k must be in 1..=64, got {k}"),
            Self::InvalidEligibleRow(row) => {
                write!(f, "eligible row {row} is stale or violates the predicate")
            }
            Self::CapacityExceeded => write!(f, "record count exceeds u32 row-slot capacity"),
            Self::GenerationExhausted => write!(f, "store generation is exhausted"),
            Self::StalePreparedBatch => {
                write!(
                    f,
                    "the store changed after this batch was prepared, or it was prepared on another store"
                )
            }
        }
    }
}

impl std::error::Error for Error {}

/// Canonical record storage with metadata indexes and exact cosine search.
///
/// Vectors are canonical in row-major, 32-byte-aligned chunks of whole rows, each row zero-padded
/// to a multiple of eight floats. Exact search scans those chunks directly, so there is no second
/// copy to build after a write. Each row also carries transient int8 codes for the first pass of
/// the certified scan; they are derived from the canonical row and never persisted.
#[derive(Clone, Debug)]
pub struct CoreStore {
    dimension: usize,
    lanes_per_row: usize,
    code_stride: usize,
    rows: Vec<RowMeta>,
    /// Each slot's timestamp in slot order, so a broad range filter scans 8 bytes per row.
    slot_timestamps: Vec<i64>,
    chunks: Vec<Chunk>,
    ids: HashMap<u64, u32>,
    users: BTreeMap<u64, BTreeSet<u32>>,
    // One flat ordered set: timestamps are usually unique, and a set per key costs ~100 B/row.
    timestamps: BTreeSet<(i64, u32)>,
    live_len: usize,
    generation: u64,
    identity: StoreIdentity,
}

/// Names one writable store, so a batch prepared on one store cannot be applied to another that
/// happens to sit at the same generation. A clone is independently writable, so it gets a new one.
#[derive(Debug)]
struct StoreIdentity(u64);

impl StoreIdentity {
    fn fresh() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Clone for StoreIdentity {
    fn clone(&self) -> Self {
        Self::fresh()
    }
}

impl CoreStore {
    pub fn new(dimension: usize) -> Result<Self, Error> {
        if dimension == 0 {
            return Err(Error::ZeroDimension);
        }
        Ok(Self {
            dimension,
            lanes_per_row: dimension.div_ceil(LANE),
            code_stride: dimension.next_multiple_of(CODE_ALIGN),
            rows: Vec::new(),
            slot_timestamps: Vec::new(),
            chunks: Vec::new(),
            ids: HashMap::new(),
            users: BTreeMap::new(),
            timestamps: BTreeSet::new(),
            live_len: 0,
            generation: 0,
            identity: StoreIdentity::fresh(),
        })
    }

    /// Restore canonical rows from a checked on-disk snapshot.
    ///
    /// This constructor preserves normalized vector bytes and tombstone slots. It
    /// is intended for storage implementations; ordinary callers should use
    /// [`CoreStore::new`] and [`CoreStore::add`].
    pub fn restore(
        dimension: usize,
        generation: u64,
        records: Vec<RestoredRecord>,
    ) -> Result<Self, Error> {
        Self::restore_iter(dimension, generation, records.into_iter().map(Ok))
    }

    /// Restore one decoded row at a time without staging a second vector store.
    /// Decoder errors propagate unchanged; no partially restored store is returned.
    pub fn restore_iter<E: From<Error>>(
        dimension: usize,
        generation: u64,
        records: impl IntoIterator<Item = Result<RestoredRecord, E>>,
    ) -> Result<Self, E> {
        let mut store = Self::new(dimension)?;
        let records = records.into_iter();
        // Snapshots know their row count; reserve once instead of growing by doubling.
        let expected = records.size_hint().0;
        store.rows.reserve_exact(expected);
        store.ids.reserve(expected);
        for restored in records {
            let restored = restored?;
            if store.ids.contains_key(&restored.id) {
                return Err(Error::DuplicateId(restored.id).into());
            }
            validate_stored_vector(&restored.vector, dimension)?;
            let slot = u32::try_from(store.rows.len()).map_err(|_| Error::CapacityExceeded)?;
            store.ids.insert(restored.id, slot);
            if restored.live {
                store
                    .users
                    .entry(restored.user_id)
                    .or_default()
                    .insert(slot);
                store.timestamps.insert((restored.timestamp, slot));
                store.live_len += 1;
            }
            store.push_row(
                RowMeta {
                    id: restored.id,
                    user_id: restored.user_id,
                    timestamp: restored.timestamp,
                    live: restored.live,
                },
                &restored.vector,
            );
        }
        store.generation = generation;
        Ok(store)
    }

    fn push_row(&mut self, meta: RowMeta, vector: &[f32]) {
        self.push_row_prepared(meta, vector, None);
    }

    /// `prepared` carries codes and scale already computed by `quantize_into` for this vector.
    fn push_row_prepared(
        &mut self,
        meta: RowMeta,
        vector: &[f32],
        prepared: Option<(&[i8], CodeScale)>,
    ) {
        debug_assert_eq!(vector.len(), self.dimension);
        let slot = self.rows.len();
        if slot.is_multiple_of(CHUNK_ROWS) {
            // Later chunks are allocated whole; the first grows from empty so small stores stay
            // small. Chunks never move, so no regrow copies more than one chunk.
            let rows = if slot == 0 { 0 } else { CHUNK_ROWS };
            self.chunks.push(Chunk {
                vectors: Vec::with_capacity(rows * self.lanes_per_row),
                codes: Vec::with_capacity(rows * self.code_stride),
                row_codes: Vec::with_capacity(rows * self.code_stride),
                scales: Vec::with_capacity(rows),
            });
        }
        let chunk = self.chunks.last_mut().expect("a chunk was just ensured");
        let start = chunk.vectors.len();
        chunk
            .vectors
            .resize(start + self.lanes_per_row, Lane::default());
        for (lane, values) in chunk.vectors[start..].iter_mut().zip(vector.chunks(LANE)) {
            lane.0[..values.len()].copy_from_slice(values);
        }
        let lane = slot % CHUNK_ROWS % BLOCK_SPAN;
        if lane == 0 {
            // A new block is allocated whole; lanes past the last row stay zero.
            chunk
                .codes
                .resize(chunk.codes.len() + int8::BLOCK_ROWS * self.code_stride, 0);
        }
        let code_start = chunk.row_codes.len();
        let scale = match prepared {
            Some((codes, scale)) => {
                chunk.row_codes.extend_from_slice(codes);
                scale
            }
            None => quantize_into(vector, self.code_stride, &mut chunk.row_codes),
        };
        let block_start = chunk.codes.len() - int8::BLOCK_ROWS * self.code_stride;
        int8::scatter_row(
            &mut chunk.codes[block_start..],
            lane,
            &chunk.row_codes[code_start..],
        );
        chunk.scales.push(scale);
        self.slot_timestamps.push(meta.timestamp);
        self.rows.push(meta);
    }

    /// The padded row (a multiple of eight floats, zero tail) as stored.
    fn padded_row(&self, slot: u32) -> &[f32] {
        let chunk = &self.chunks[slot as usize / CHUNK_ROWS];
        let start = slot as usize % CHUNK_ROWS * self.lanes_per_row;
        let lanes = &chunk.vectors[start..start + self.lanes_per_row];
        // SAFETY: `Lane` is `repr(C)` around `[f32; 8]` with size 32 and align 32, so a slice of
        // lanes is a contiguous, initialized run of `8 * lanes.len()` f32 values.
        unsafe { std::slice::from_raw_parts(lanes.as_ptr().cast::<f32>(), lanes.len() * LANE) }
    }

    fn row(&self, slot: u32) -> &[f32] {
        &self.padded_row(slot)[..self.dimension]
    }

    /// The row-major int8 codes of `slot` and its scale.
    fn code_row(&self, slot: u32) -> (&[i8], CodeScale) {
        let chunk = &self.chunks[slot as usize / CHUNK_ROWS];
        let row = slot as usize % CHUNK_ROWS;
        let start = row * self.code_stride;
        (
            &chunk.row_codes[start..start + self.code_stride],
            chunk.scales[row],
        )
    }

    /// Hint the CPU to start loading `slot`'s row codes, for sparse scans.
    #[inline(always)]
    fn prefetch_code_row(&self, slot: u32) {
        // The slot is caller-supplied and not yet validated: an invalid one just skips the hint.
        let Some(chunk) = self.chunks.get(slot as usize / CHUNK_ROWS) else {
            return;
        };
        let start = slot as usize % CHUNK_ROWS * self.code_stride;
        if let Some(row) = chunk.row_codes.get(start..start + self.code_stride) {
            for line in row.chunks(64) {
                prefetch(line.as_ptr());
            }
        }
    }

    /// The interleaved int8 code block holding `slot`, and the scales of that block's rows.
    fn code_block(&self, slot: u32) -> (&[i8], &[CodeScale]) {
        let chunk = &self.chunks[slot as usize / CHUNK_ROWS];
        let first = slot as usize % CHUNK_ROWS / BLOCK_SPAN * BLOCK_SPAN;
        let bytes = int8::BLOCK_ROWS * self.code_stride;
        let start = first / BLOCK_SPAN * bytes;
        (
            &chunk.codes[start..start + bytes],
            &chunk.scales[first..(first + BLOCK_SPAN).min(chunk.scales.len())],
        )
    }

    /// Whether a batched scan should use the interleaved blocks: they compute every lane of each
    /// touched block, so below one eligible row in four lanes the row-major codes win (GloVe-100,
    /// 1000-query batches). Single queries always use the row-major codes: they are bound by
    /// memory reads, and rows read only the eligible rows; measured faster at d = 100 and 256.
    fn blocks_dense_enough(&self, slots: &[u32]) -> bool {
        let blocks = block_runs(slots).count();
        slots.len() * 4 >= blocks * BLOCK_SPAN
    }

    fn view(&self, slot: u32) -> RecordRef<'_> {
        let meta = &self.rows[slot as usize];
        RecordRef {
            id: meta.id,
            user_id: meta.user_id,
            timestamp: meta.timestamp,
            vector: self.row(slot),
            live: meta.live,
        }
    }

    pub fn dimension(&self) -> usize {
        self.dimension
    }

    /// Total allocated row slots, including tombstones.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn live_len(&self) -> usize {
        self.live_len
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Bytes held by canonical vectors and their int8 scan codes, including row padding and spare
    /// capacity.
    pub fn vector_bytes(&self) -> usize {
        self.chunks
            .iter()
            .map(|chunk| {
                chunk.vectors.capacity() * std::mem::size_of::<Lane>()
                    + chunk.codes.capacity()
                    + chunk.row_codes.capacity()
                    + chunk.scales.capacity() * std::mem::size_of::<CodeScale>()
            })
            .sum()
    }

    pub fn record(&self, slot: u32) -> Option<RecordRef<'_>> {
        ((slot as usize) < self.rows.len()).then(|| self.view(slot))
    }

    pub fn get(&self, id: u64) -> Option<RecordRef<'_>> {
        self.ids.get(&id).map(|&slot| self.view(slot))
    }

    pub fn slot_of(&self, id: u64) -> Option<u32> {
        self.ids.get(&id).copied()
    }

    pub fn records(&self) -> impl ExactSizeIterator<Item = (u32, RecordRef<'_>)> {
        (0..self.rows.len() as u32).map(|slot| (slot, self.view(slot)))
    }

    /// A copy that holds only live rows, one generation later.
    ///
    /// Deleted rows keep their slot, vector and ID until this runs, so their IDs cannot be added
    /// again before it. Slots change, so anything keyed by slot must be rebuilt from the copy.
    /// It is built next to `self`, so the peak is the live rows twice.
    pub fn compacted(&self) -> Result<Self, Error> {
        let generation = self
            .generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        Self::restore_iter(
            self.dimension,
            generation,
            self.records()
                .filter(|(_, record)| record.is_live())
                .map(|(_, record)| {
                    Ok::<_, Error>(RestoredRecord {
                        id: record.id(),
                        user_id: record.user_id(),
                        timestamp: record.timestamp(),
                        vector: record.vector().to_vec(),
                        live: true,
                    })
                }),
        )
    }

    pub fn add(
        &mut self,
        id: u64,
        user_id: u64,
        timestamp: i64,
        vector: impl AsRef<[f32]>,
    ) -> Result<u32, Error> {
        if self.ids.contains_key(&id) {
            return Err(Error::DuplicateId(id));
        }
        let vector = normalize_vector(vector.as_ref(), self.dimension)?;
        self.add_normalized(id, user_id, timestamp, vector)
    }

    fn add_normalized(
        &mut self,
        id: u64,
        user_id: u64,
        timestamp: i64,
        vector: Vec<f32>,
    ) -> Result<u32, Error> {
        self.add_prepared(id, user_id, timestamp, &vector, None, None)
    }

    fn add_prepared(
        &mut self,
        id: u64,
        user_id: u64,
        timestamp: i64,
        vector: &[f32],
        prepared: Option<(&[i8], CodeScale)>,
        deferred: Option<DeferredIndexes<'_>>,
    ) -> Result<u32, Error> {
        debug_assert!(!self.ids.contains_key(&id));
        debug_assert_eq!(vector.len(), self.dimension);
        let slot = u32::try_from(self.rows.len()).map_err(|_| Error::CapacityExceeded)?;
        let generation = self.next_generation()?;

        self.push_row_prepared(
            RowMeta {
                id,
                user_id,
                timestamp,
                live: true,
            },
            vector,
            prepared,
        );
        match deferred {
            Some((ids, timestamps)) => {
                ids.push((id, slot));
                timestamps.push((timestamp, slot));
            }
            None => {
                self.ids.insert(id, slot);
                self.timestamps.insert((timestamp, slot));
            }
        }
        self.users.entry(user_id).or_default().insert(slot);
        self.live_len += 1;
        self.generation = generation;
        Ok(slot)
    }

    pub fn delete(&mut self, id: u64) -> Result<(), Error> {
        let slot = *self.ids.get(&id).ok_or(Error::UnknownId(id))?;
        let record = self.rows[slot as usize];
        if !record.live {
            return Err(Error::AlreadyDeleted(id));
        }
        let generation = self.next_generation()?;

        self.rows[slot as usize].live = false;
        let remove_user = self.users.get_mut(&record.user_id).is_some_and(|slots| {
            slots.remove(&slot);
            slots.is_empty()
        });
        if remove_user {
            self.users.remove(&record.user_id);
        }
        self.timestamps.remove(&(record.timestamp, slot));
        self.live_len -= 1;
        self.generation = generation;
        Ok(())
    }

    /// Validate an ordered batch without changing canonical state.
    pub fn validate_batch(&self, mutations: &[Mutation<'_>]) -> Result<(), Error> {
        self.prepare_batch(mutations).map(drop)
    }

    /// Validate and normalize an ordered batch without changing the store, so a caller can do
    /// other fallible work (a write-ahead log) and then apply it with `apply_prepared`.
    pub fn prepare(&self, mutations: &[Mutation<'_>]) -> Result<PreparedBatch, Error> {
        Ok(PreparedBatch {
            store: self.identity.0,
            generation: self.generation,
            mutations: self.prepare_batch(mutations)?,
        })
    }

    /// Apply a batch from `prepare`. Fails, changing nothing, if the store changed since or the
    /// batch was prepared on another store.
    pub fn apply_prepared(&mut self, batch: PreparedBatch) -> Result<(), Error> {
        if batch.store != self.identity.0 || batch.generation != self.generation {
            return Err(Error::StalePreparedBatch);
        }
        self.apply_owned(batch.mutations)
    }

    /// Validate an ordered batch completely before applying any mutation.
    pub fn apply_batch(&mut self, mutations: &[Mutation<'_>]) -> Result<(), Error> {
        let batch = self.prepare_batch(mutations)?;
        self.apply_owned(batch)
    }

    fn apply_owned(&mut self, batch: Prepared) -> Result<(), Error> {
        let (dimension, stride) = (self.dimension, self.code_stride);
        // A large add-only batch builds the timestamp index in bulk (a sorted run merged by
        // `append` costs O(n), not one random B-tree descent per row) and sizes the ID map once.
        let adds = batch.scales.len();
        let bulk = adds >= PARALLEL_PREPARE_MIN_ADDS
            && adds == batch.mutations.len()
            && adds * 8 >= self.rows.len();
        let (mut new_ids, mut new_timestamps) = if bulk {
            (Vec::with_capacity(adds), Vec::with_capacity(adds))
        } else {
            (Vec::new(), Vec::new())
        };
        for mutation in batch.mutations {
            match mutation {
                OwnedMutation::Add {
                    id,
                    user_id,
                    timestamp,
                    row,
                } => {
                    let vector = &batch.vectors[row * dimension..(row + 1) * dimension];
                    let codes = &batch.codes[row * stride..(row + 1) * stride];
                    self.add_prepared(
                        id,
                        user_id,
                        timestamp,
                        vector,
                        Some((codes, batch.scales[row])),
                        bulk.then_some((&mut new_ids, &mut new_timestamps)),
                    )?;
                }
                OwnedMutation::Delete(id) => self.delete(id)?,
            }
        }
        if bulk {
            // IDs were checked unique against the store and the batch in `prepare_batch`.
            new_timestamps.sort_unstable();
            self.ids.reserve(new_ids.len());
            self.ids.extend(new_ids);
            self.timestamps
                .append(&mut new_timestamps.into_iter().collect());
        }
        Ok(())
    }

    fn prepare_batch(&self, mutations: &[Mutation<'_>]) -> Result<Prepared, Error> {
        let mut batch = Prepared::default();
        if mutations.is_empty() {
            return Ok(batch);
        }
        let mutation_count =
            u64::try_from(mutations.len()).map_err(|_| Error::GenerationExhausted)?;
        self.generation
            .checked_add(mutation_count)
            .ok_or(Error::GenerationExhausted)?;

        let mut states = HashMap::<u64, bool>::with_capacity(mutations.len());
        let mut adds: Vec<&[f32]> = Vec::new();
        batch.mutations.reserve(mutations.len());
        let mut next_len = self.rows.len();
        for mutation in mutations {
            match mutation {
                Mutation::Add {
                    id,
                    user_id,
                    timestamp,
                    vector,
                } => {
                    if self.ids.contains_key(id) || states.contains_key(id) {
                        return Err(Error::DuplicateId(*id));
                    }
                    u32::try_from(next_len).map_err(|_| Error::CapacityExceeded)?;
                    next_len = next_len.checked_add(1).ok_or(Error::CapacityExceeded)?;
                    if vector.len() != self.dimension {
                        return Err(Error::DimensionMismatch {
                            expected: self.dimension,
                            actual: vector.len(),
                        });
                    }
                    batch.mutations.push(OwnedMutation::Add {
                        id: *id,
                        user_id: *user_id,
                        timestamp: *timestamp,
                        row: adds.len(),
                    });
                    adds.push(vector);
                    states.insert(*id, true);
                }
                Mutation::Delete(id) => {
                    let live = states
                        .get(id)
                        .copied()
                        .or_else(|| self.ids.get(id).map(|slot| self.rows[*slot as usize].live));
                    match live {
                        None => return Err(Error::UnknownId(*id)),
                        Some(false) => return Err(Error::AlreadyDeleted(*id)),
                        Some(true) => {}
                    }
                    batch.mutations.push(OwnedMutation::Delete(*id));
                    states.insert(*id, false);
                }
            }
        }

        // Normalize and quantize every added vector into flat buffers, split over the pool for
        // large batches. Structural checks passed above, so the first bad vector is the error.
        let (dimension, stride) = (self.dimension, self.code_stride);
        let parts = if adds.len() >= PARALLEL_PREPARE_MIN_ADDS {
            pool::threads().min(adds.len())
        } else {
            1
        };
        let per = adds.len().div_ceil(parts).max(1);
        let pieces = pool::run(parts, &|part| -> Result<_, Error> {
            let rows = &adds[(part * per).min(adds.len())..((part + 1) * per).min(adds.len())];
            let mut vectors = Vec::with_capacity(rows.len() * dimension);
            let mut codes = Vec::with_capacity(rows.len() * stride);
            let mut scales = Vec::with_capacity(rows.len());
            for vector in rows {
                let start = vectors.len();
                normalize_into(vector, &mut vectors)?;
                scales.push(quantize_into(&vectors[start..], stride, &mut codes));
            }
            Ok((vectors, codes, scales))
        });
        batch.vectors.reserve(adds.len() * dimension);
        batch.codes.reserve(adds.len() * stride);
        batch.scales.reserve(adds.len());
        for piece in pieces {
            let (vectors, codes, scales) = piece?;
            batch.vectors.extend_from_slice(&vectors);
            batch.codes.extend_from_slice(&codes);
            batch.scales.extend_from_slice(&scales);
        }
        Ok(batch)
    }

    /// Return matching live row slots in ascending slot order.
    pub fn filter(&self, predicate: &Predicate) -> Vec<u32> {
        if predicate.timestamp.is_empty() {
            return Vec::new();
        }

        match predicate.user_id {
            Some(user_id) => self
                .users
                .get(&user_id)
                .into_iter()
                .flatten()
                .copied()
                // The dense timestamp column is 8 bytes a row; RowMeta is a full cache line apart.
                .filter(|&slot| {
                    predicate
                        .timestamp
                        .contains(self.slot_timestamps[slot as usize])
                })
                .collect(),
            // No tombstones: every slot is live, so skip reading row metadata.
            None if predicate.timestamp == TimestampRange::ALL
                && self.live_len == self.rows.len() =>
            {
                (0..self.rows.len()).map(|slot| slot as u32).collect()
            }
            None if predicate.timestamp == TimestampRange::ALL => self.scan_live(|_| true),
            None => {
                let range = self
                    .timestamp_range(predicate.timestamp)
                    .map(|&(_, slot)| slot);
                // Index traversal plus sort costs far more per row than a sequential slot-order
                // scan, so a broad range abandons the index after a bounded probe.
                // The probe is a fixed 1/RANGE_SCAN_PROBE_DIVISOR (1/32) of the rows. It was
                // measured on one host only; it picks between two exact paths, so it can cost speed
                // on other hosts but never changes results.
                let probe_limit = self.rows.len() / RANGE_SCAN_PROBE_DIVISOR;
                let mut slots = Vec::new();
                for slot in range {
                    if slots.len() == probe_limit {
                        return self.scan_timestamps(predicate.timestamp);
                    }
                    slots.push(slot);
                }
                slots.sort_unstable();
                slots
            }
        }
    }

    /// Count matching live rows without materializing or sorting row slots.
    pub fn filter_count(&self, predicate: &Predicate) -> usize {
        if predicate.timestamp.is_empty() {
            return 0;
        }

        match predicate.user_id {
            Some(user_id) => self.users.get(&user_id).map_or(0, |slots| {
                slots
                    .iter()
                    .filter(|&&slot| {
                        predicate
                            .timestamp
                            .contains(self.rows[slot as usize].timestamp)
                    })
                    .count()
            }),
            None if predicate.timestamp == TimestampRange::ALL => self.live_len,
            None => self.timestamp_range(predicate.timestamp).count(),
        }
    }

    fn timestamp_range(
        &self,
        range: TimestampRange,
    ) -> std::collections::btree_set::Range<'_, (i64, u32)> {
        let lower = (range.lower.unwrap_or(i64::MIN), 0);
        // Slots start at zero, so (upper, 0) is the first entry at `upper`.
        let upper = range
            .upper
            .map_or(Bound::Unbounded, |upper| Bound::Excluded((upper, 0)));
        self.timestamps.range((Bound::Included(lower), upper))
    }

    /// Slots whose timestamp is in `range`, in slot order. With no tombstones this reads only the
    /// timestamp column and appends without a branch per row.
    fn scan_timestamps(&self, range: TimestampRange) -> Vec<u32> {
        if self.live_len != self.rows.len() {
            return self.scan_live(|record| range.contains(record.timestamp));
        }
        let mut slots = Vec::<u32>::with_capacity(self.slot_timestamps.len());
        let spare = slots.spare_capacity_mut();
        let mut kept = 0;
        for (slot, &timestamp) in self.slot_timestamps.iter().enumerate() {
            // Write every slot, advance only past kept ones: kept <= slot < capacity.
            spare[kept].write(slot as u32);
            kept += usize::from(range.contains(timestamp));
        }
        // SAFETY: the first `kept` elements were each written above.
        unsafe { slots.set_len(kept) };
        slots.shrink_to_fit();
        slots
    }

    fn scan_live(&self, keep: impl Fn(&RowMeta) -> bool) -> Vec<u32> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, record)| record.live && keep(record))
            .map(|(slot, _)| slot as u32)
            .collect()
    }

    pub fn search(
        &self,
        query: impl AsRef<[f32]>,
        predicate: &Predicate,
        k: usize,
    ) -> Result<SearchOutput, Error> {
        if !(1..=64).contains(&k) {
            return Err(Error::InvalidK(k));
        }
        let query = normalize_vector(query.as_ref(), self.dimension)?;
        let slots = self.filter(predicate);
        self.scan_rows(&query, predicate, &slots, k, ExactScan::Auto, false)
    }

    /// FP64-accumulating reference search used to verify optimized exact routes.
    #[doc(hidden)]
    pub fn search_reference(
        &self,
        query: impl AsRef<[f32]>,
        predicate: &Predicate,
        k: usize,
    ) -> Result<SearchOutput, Error> {
        if !(1..=64).contains(&k) {
            return Err(Error::InvalidK(k));
        }
        let query = normalize_vector(query.as_ref(), self.dimension)?;
        let slots = self.filter(predicate);
        self.search_normalized_rows_reference(&query, predicate, &slots, k)
    }

    /// Exact search with an explicit CPU scan strategy; `search` uses [`ExactScan::Auto`].
    pub fn search_with_scan(
        &self,
        query: impl AsRef<[f32]>,
        predicate: &Predicate,
        k: usize,
        scan: ExactScan,
    ) -> Result<SearchOutput, Error> {
        if !(1..=64).contains(&k) {
            return Err(Error::InvalidK(k));
        }
        let query = normalize_vector(query.as_ref(), self.dimension)?;
        let slots = self.filter(predicate);
        self.scan_rows(&query, predicate, &slots, k, scan, false)
    }

    /// Exact search for many queries under one predicate, in query order.
    ///
    /// Results are identical to calling [`CoreStore::search`] per query. Above a few thousand
    /// eligible rows the scan runs four queries per pass over each row, so a row's codes are read
    /// once per four queries instead of once per query, and the rows are split over the scan pool.
    pub fn search_batch(
        &self,
        queries: &[f32],
        predicate: &Predicate,
        k: usize,
    ) -> Result<Vec<SearchOutput>, Error> {
        if !(1..=64).contains(&k) {
            return Err(Error::InvalidK(k));
        }
        if !queries.len().is_multiple_of(self.dimension) {
            return Err(Error::DimensionMismatch {
                expected: self.dimension,
                actual: queries.len(),
            });
        }
        let normalized = queries
            .chunks_exact(self.dimension)
            .map(|query| normalize_vector(query, self.dimension))
            .collect::<Result<Vec<_>, _>>()?;
        if normalized.is_empty() {
            return Ok(Vec::new());
        }
        let slots = self.filter(predicate);
        let Some((_, kernel)) = int8_dot_implementation()
            .filter(|_| self.dimension <= INT8_MAX_DIMENSION && slots.len() >= int8_min_rows())
        else {
            // Small scans: one certified single-thread scan per query, queries split over the pool.
            let parts = pool::threads().min(normalized.len());
            let per = normalized.len().div_ceil(parts);
            let mut out = Vec::with_capacity(normalized.len());
            for part in pool::run(parts, &|part| {
                let range =
                    (part * per).min(normalized.len())..((part + 1) * per).min(normalized.len());
                normalized[range]
                    .iter()
                    .map(|query| {
                        self.scan_rows(query, predicate, &slots, k, ExactScan::Certified, false)
                    })
                    .collect::<Vec<_>>()
            }) {
                for result in part {
                    out.push(result?);
                }
            }
            return Ok(out);
        };
        let exact_dot = dot_implementation();
        let dense = self.blocks_dense_enough(&slots);
        let row_kernel = int8::select_row();
        let prepared: Vec<Int8Query> = normalized
            .iter()
            .map(|query| Int8Query::new(query, self.code_stride))
            .collect();
        let parts = pool::threads().min(slots.len().div_ceil(BLOCK_SPAN)).max(1);
        let per = slots.len().div_ceil(parts);
        let scan_part = |part: usize| -> Vec<TopK> {
            let start = (part * per).min(slots.len());
            let end = (start + per).min(slots.len());
            let mut best: Vec<TopK> = (0..prepared.len()).map(|_| TopK::new(k)).collect();
            // Slots come from `filter` under `&self`, so they need no per-row revalidation.
            let mut thresholds = vec![f64::NEG_INFINITY; prepared.len()];
            let consider = |best: &mut [TopK],
                            thresholds: &mut [f64],
                            query: usize,
                            slot: u32,
                            dot: i32,
                            row: CodeScale| {
                if prepared[query].upper(dot, row) >= thresholds[query] {
                    best[query].offer(
                        self.rows[slot as usize].id,
                        (1.0 - exact_dot(&normalized[query], self.row(slot))) as f32,
                    );
                    thresholds[query] = int8_threshold(&best[query]);
                }
            };
            let part_slots = &slots[start..end];
            if !dense {
                // Each row's codes stay in L1 while every query passes over them.
                for (index, &slot) in part_slots.iter().enumerate() {
                    if let Some(&ahead) = part_slots.get(index + PREFETCH_ROWS) {
                        self.prefetch_code_row(ahead);
                    }
                    let (row, scale) = self.code_row(slot);
                    for (query, query8) in prepared.iter().enumerate() {
                        let dot = row_kernel(&query8.codes, row, scale.sum);
                        consider(&mut best, &mut thresholds, query, slot, dot, scale);
                    }
                }
            } else {
                // Each block's codes stay in L1 while every query passes over them.
                for run in block_runs(part_slots) {
                    let (block, scales) = self.code_block(run[0]);
                    let sums = block_sums(scales);
                    let (first, lanes, row_scale, row_l1) = block_screen_inputs(run, scales);
                    for (query, query8) in prepared.iter().enumerate() {
                        let dots = kernel(&query8.codes, block, &sums);
                        let mut hits =
                            screen_block(query8, &dots, &row_scale, &row_l1, thresholds[query]);
                        hits &= lanes;
                        while hits != 0 {
                            let lane = hits.trailing_zeros() as usize;
                            hits &= hits - 1;
                            let slot = first + lane as u32;
                            consider(
                                &mut best,
                                &mut thresholds,
                                query,
                                slot,
                                dots[lane],
                                scales[lane],
                            );
                        }
                    }
                }
            }
            best
        };
        let mut merged: Vec<TopK> = (0..prepared.len()).map(|_| TopK::new(k)).collect();
        for part in pool::run(parts, &scan_part) {
            for (target, found) in merged.iter_mut().zip(part) {
                for hit in found.into_hits() {
                    target.offer(hit.id, hit.distance);
                }
            }
        }
        Ok(merged
            .into_iter()
            .map(|best| SearchOutput {
                hits: best.into_hits(),
                evaluated_rows: slots.len(),
            })
            .collect())
    }

    /// Exact search over a previously compiled canonical eligibility list.
    ///
    /// Every row is revalidated against current canonical state and the predicate, so a stale or
    /// malformed derived plan fails closed rather than changing search semantics.
    pub fn search_rows(
        &self,
        query: impl AsRef<[f32]>,
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
    ) -> Result<SearchOutput, Error> {
        if !(1..=64).contains(&k) {
            return Err(Error::InvalidK(k));
        }
        let query = normalize_vector(query.as_ref(), self.dimension)?;
        self.search_normalized_rows_optimized(&query, predicate, slots, k)
    }

    /// FP64-accumulating reference search over a compiled eligibility list.
    #[doc(hidden)]
    pub fn search_rows_reference(
        &self,
        query: impl AsRef<[f32]>,
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
    ) -> Result<SearchOutput, Error> {
        if !(1..=64).contains(&k) {
            return Err(Error::InvalidK(k));
        }
        let query = normalize_vector(query.as_ref(), self.dimension)?;
        self.search_normalized_rows_reference(&query, predicate, slots, k)
    }

    /// Revalidate one compiled row: strictly ascending, live, and matching the predicate.
    fn eligible_row(
        &self,
        slot: u32,
        previous: &mut Option<u32>,
        predicate: &Predicate,
    ) -> Result<&RowMeta, Error> {
        if previous.is_some_and(|prior| slot <= prior) {
            return Err(Error::InvalidEligibleRow(slot));
        }
        *previous = Some(slot);
        match self.rows.get(slot as usize) {
            Some(row)
                if row.live
                    && predicate.user_id.is_none_or(|user| user == row.user_id)
                    && predicate.timestamp.contains(row.timestamp) =>
            {
                Ok(row)
            }
            _ => Err(Error::InvalidEligibleRow(slot)),
        }
    }

    fn search_normalized_rows_reference(
        &self,
        query: &[f32],
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
    ) -> Result<SearchOutput, Error> {
        #[cfg(test)]
        REFERENCE_SCANS.set(REFERENCE_SCANS.get() + 1);
        let mut best = TopK::new(k);
        let dot = dot_implementation();
        let mut previous = None;
        for &slot in slots {
            let row = self.eligible_row(slot, &mut previous, predicate)?;
            best.offer(row.id, (1.0 - dot(query, self.row(slot))) as f32);
        }
        Ok(SearchOutput {
            hits: best.into_hits(),
            evaluated_rows: slots.len(),
        })
    }

    fn search_normalized_rows_optimized(
        &self,
        query: &[f32],
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
    ) -> Result<SearchOutput, Error> {
        self.search_normalized_rows_with_scan(query, predicate, slots, k, ExactScan::Auto)
    }

    fn search_normalized_rows_with_scan(
        &self,
        query: &[f32],
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
        scan: ExactScan,
    ) -> Result<SearchOutput, Error> {
        self.scan_rows(query, predicate, slots, k, scan, true)
    }

    /// `validate` re-checks every slot against canonical state and the predicate. Slots that
    /// `filter` just produced under `&self` are valid by construction, so the public search
    /// routes skip that per-row read of row metadata; caller-supplied plans keep it.
    fn scan_rows(
        &self,
        query: &[f32],
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
        scan: ExactScan,
        validate: bool,
    ) -> Result<SearchOutput, Error> {
        if scan == ExactScan::Legacy {
            return self.search_normalized_rows_legacy(query, predicate, slots, k);
        }
        // The int8 pass reads a quarter of the bytes; it loses below a few thousand rows, where
        // quantizing the query costs more than the rows it saves (sq8-certified probe). It needs
        // no FP32 kernel, so it is chosen first; FP64 is the fallback when neither screen exists.
        let int8 = int8_dot_implementation()
            .filter(|_| self.dimension <= INT8_MAX_DIMENSION)
            .filter(|_| {
                scan == ExactScan::Int8
                    || (scan == ExactScan::Auto && slots.len() >= int8_min_rows())
            })
            .map(|_| Int8Query::new(query, self.code_stride));
        let fp32 = fp32_dot_implementation().zip(fp32_dot_error_bound(self.dimension));
        if int8.is_none() && fp32.is_none() {
            return self.search_normalized_rows_reference(query, predicate, slots, k);
        }
        // Pad the query like the stored rows so the FP32 pass runs whole lanes with no tail.
        let mut padded_query = vec![0.0; self.lanes_per_row * LANE];
        padded_query[..self.dimension].copy_from_slice(query);
        let exact_dot = dot_implementation();
        let row_kernel = int8::select_row();
        let parts = match scan {
            ExactScan::Certified | ExactScan::Int8 | ExactScan::Legacy => 1,
            ExactScan::Parallel => pool::threads(),
            ExactScan::Auto => (slots.len() * self.dimension
                / if int8.is_some() {
                    PARALLEL_MIN_WORK_PER_THREAD_INT8
                } else {
                    PARALLEL_MIN_WORK_PER_THREAD
                })
            .clamp(1, pool::threads()),
        }
        .min(slots.len().max(1));
        let chunk = slots.len().div_ceil(parts).max(1);
        let scan_chunk = |part: usize| -> Result<TopK, Error> {
            let start = (part * chunk).min(slots.len());
            let end = (start + chunk).min(slots.len());
            // Seed with the previous chunk's last slot so ascending order is checked across chunks.
            let mut previous = start.checked_sub(1).map(|prior| slots[prior]);
            let mut best = TopK::new(k);
            let part_slots = &slots[start..end];
            if let Some(query8) = &int8 {
                // The exact running cutoff only shrinks, so a row whose similarity upper bound
                // misses it can never reach the final top k.
                let mut threshold = f64::NEG_INFINITY;
                for (index, &slot) in part_slots.iter().enumerate() {
                    if let Some(&ahead) = part_slots.get(index + PREFETCH_ROWS) {
                        self.prefetch_code_row(ahead);
                    }
                    if validate {
                        self.eligible_row(slot, &mut previous, predicate)?;
                    }
                    let (row, scale) = self.code_row(slot);
                    if query8.upper(row_kernel(&query8.codes, row, scale.sum), scale) >= threshold {
                        best.offer(
                            self.rows[slot as usize].id,
                            (1.0 - exact_dot(query, self.row(slot))) as f32,
                        );
                        threshold = int8_threshold(&best);
                    }
                }
                return Ok(best);
            }
            let (approximate_dot, error_bound) =
                fp32.expect("without an int8 query an FP32 screen was checked above");
            for &slot in part_slots {
                if validate {
                    self.eligible_row(slot, &mut previous, predicate)?;
                }
                let candidate = best.cutoff().is_none_or(|cutoff| {
                    1.0 - approximate_dot(&padded_query, self.padded_row(slot))
                        <= cutoff + 2.0 * error_bound
                });
                if candidate {
                    best.offer(
                        self.rows[slot as usize].id,
                        (1.0 - exact_dot(query, self.row(slot))) as f32,
                    );
                }
            }
            Ok(best)
        };
        let mut best = TopK::new(k);
        // The first failing chunk carries the same error a sequential scan would report.
        for part in pool::run(parts, &scan_chunk) {
            for hit in part?.into_hits() {
                best.offer(hit.id, hit.distance);
            }
        }
        Ok(SearchOutput {
            hits: best.into_hits(),
            evaluated_rows: slots.len(),
        })
    }

    /// The single-thread route the v2 paper measured: two-pass certified FP32 up to
    /// `LEGACY_CERTIFIED_FP32_MAX_ROWS` eligible rows, FP64 accumulation above.
    fn search_normalized_rows_legacy(
        &self,
        query: &[f32],
        predicate: &Predicate,
        slots: &[u32],
        k: usize,
    ) -> Result<SearchOutput, Error> {
        if slots.len() > LEGACY_CERTIFIED_FP32_MAX_ROWS {
            return self.search_normalized_rows_reference(query, predicate, slots, k);
        }
        let Some(approximate_dot) = fp32_dot_implementation() else {
            return self.search_normalized_rows_reference(query, predicate, slots, k);
        };
        let Some(error_bound) = fp32_dot_error_bound(self.dimension) else {
            return self.search_normalized_rows_reference(query, predicate, slots, k);
        };
        // Pad the query like the stored rows so the FP32 pass runs whole lanes with no tail.
        let mut padded_query = vec![0.0; self.lanes_per_row * LANE];
        padded_query[..self.dimension].copy_from_slice(query);
        let mut approximate_best = TopK::new(k);
        let mut candidates = Vec::with_capacity(k * 2);
        let mut previous = None;
        for &slot in slots {
            let row = self.eligible_row(slot, &mut previous, predicate)?;
            let approximate_distance = 1.0 - approximate_dot(&padded_query, self.padded_row(slot));
            approximate_best.offer(row.id, approximate_distance);
            // Every row that could still reach the exact top k after FP32 error is re-ranked.
            if approximate_best
                .cutoff()
                .is_none_or(|cutoff| approximate_distance <= cutoff + 2.0 * error_bound)
            {
                candidates.push(slot);
            }
        }

        let exact_dot = dot_implementation();
        let mut best = TopK::new(k);
        for slot in candidates {
            best.offer(
                self.rows[slot as usize].id,
                (1.0 - exact_dot(query, self.row(slot))) as f32,
            );
        }
        Ok(SearchOutput {
            hits: best.into_hits(),
            evaluated_rows: slots.len(),
        })
    }

    fn next_generation(&self) -> Result<u64, Error> {
        self.generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)
    }
}

/// ID and timestamp index entries a bulk batch collects to build in one pass.
type DeferredIndexes<'a> = (&'a mut Vec<(u64, u32)>, &'a mut Vec<(i64, u32)>);

/// A validated batch from `CoreStore::prepare`, tied to the store and generation it was checked at.
#[derive(Debug)]
pub struct PreparedBatch {
    store: u64,
    generation: u64,
    mutations: Prepared,
}

/// Mutations in order; added rows point into flat normalized vectors, codes and scales.
#[derive(Debug, Default)]
struct Prepared {
    mutations: Vec<OwnedMutation>,
    vectors: Vec<f32>,
    codes: Vec<i8>,
    scales: Vec<CodeScale>,
}

#[derive(Debug)]
enum OwnedMutation {
    Add {
        id: u64,
        user_id: u64,
        timestamp: i64,
        row: usize,
    },
    Delete(u64),
}

/// Bounded max-heap keeping the k smallest (distance, ID) pairs.
struct TopK {
    k: usize,
    heap: BinaryHeap<RankedHit>,
}

impl TopK {
    fn new(k: usize) -> Self {
        Self {
            k,
            heap: BinaryHeap::with_capacity(k),
        }
    }

    fn offer(&mut self, id: u64, distance: f32) {
        let hit = RankedHit(SearchHit { id, distance });
        if self.heap.len() < self.k {
            self.heap.push(hit);
        } else if let Some(mut worst) = self.heap.peek_mut()
            && hit < *worst
        {
            *worst = hit;
        }
    }

    /// The current k-th distance, once k rows have been offered.
    fn cutoff(&self) -> Option<f32> {
        if self.heap.len() < self.k {
            return None;
        }
        self.heap.peek().map(|worst| worst.0.distance)
    }

    fn into_hits(self) -> Vec<SearchHit> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|hit| hit.0)
            .collect()
    }
}

// Only k distances are retained; the largest (distance, ID) is replaced first.
struct RankedHit(SearchHit);

impl PartialEq for RankedHit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for RankedHit {}

impl PartialOrd for RankedHit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedHit {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .distance
            .total_cmp(&other.0.distance)
            .then_with(|| self.0.id.cmp(&other.0.id))
    }
}

/// Runtime-selected exact CPU distance implementation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuDistancePath {
    /// Portable float64 accumulation.
    Scalar,
    /// x86/x86-64 AVX2 with float64 accumulation and a scalar remainder.
    Avx2,
    /// x86/x86-64 AVX2 and FMA with two float64 accumulators.
    Avx2Fma,
    /// AArch64 NEON with float64 accumulation and a scalar remainder.
    Neon,
    /// AVX2 float32 candidate scoring with a conservative FP64 boundary verification.
    Fp32Avx2Certified,
    /// AVX2/FMA float32 candidate scoring with a conservative FP64 boundary verification.
    Fp32Avx2FmaCertified,
    /// AVX2 int8 candidate scoring with a conservative bound and FP64 rescoring.
    Int8Avx2Certified,
    /// AVX-512 VNNI int8 candidate scoring with a conservative bound and FP64 rescoring.
    Int8Avx512VnniCertified,
    /// AArch64 NEON int8 candidate scoring with a conservative bound and FP64 rescoring.
    Int8NeonCertified,
    /// Portable int8 candidate scoring with a conservative bound and FP64 rescoring.
    Int8PortableCertified,
    /// AArch64 NEON float32 candidate scoring with a conservative FP64 boundary verification.
    Fp32NeonCertified,
}

/// Exact CPU scan strategy. Every variant returns results identical to the FP64 reference.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExactScan {
    /// The single-thread route measured by the v2 paper: two-pass certified FP32 up to 4,096
    /// eligible rows and FP64 accumulation above. Kept so those numbers stay reproducible.
    Legacy,
    /// Single-pass certified FP32 at any eligible count, one thread.
    Certified,
    /// Certified FP32 split across every scan-pool thread regardless of size.
    Parallel,
    /// Certified int8 first pass (a quarter of the FP32 bytes) with FP64 rescoring, one thread.
    /// Uses the best int8 kernel for the CPU (AVX-512 VNNI, AVX2, NEON or portable).
    Int8,
    /// Certified FP32, or int8 once E reaches `INT8_MIN_ROWS` (`INT8_MIN_ROWS_VNNI` with AVX-512
    /// VNNI), split across the scan pool once E*D exceeds the measured threshold. Int8 is used
    /// only up to `INT8_MAX_DIMENSION`; above it the FP32 (or, for D >= 2^21, FP64) path runs.
    #[default]
    Auto,
}

// Auto switches the certified first pass from FP32 to int8 at this many eligible rows.
// Chosen between the probe's loss at E=1k and its win at E=10k on one host. Both sides of the
// switch are exact, so a different host can only see a speed difference, never other results.
const INT8_MIN_ROWS: usize = 4_096;
// With AVX-512 VNNI the int8 pass already beat certified FP32 at 2,897 rows and lost at 290
// (4-vCPU Xeon, D=256), so the switch moves down.
const INT8_MIN_ROWS_VNNI: usize = 1_024;

/// Eligible rows at which `Auto` switches the certified first pass from FP32 to int8.
fn int8_min_rows() -> usize {
    match int8_dot_implementation() {
        Some((int8::Isa::Avx512Vnni, _)) => INT8_MIN_ROWS_VNNI,
        _ => INT8_MIN_ROWS,
    }
}
// Added vectors in one batch before normalization and quantization are split over the pool.
const PARALLEL_PREPARE_MIN_ADDS: usize = 4_096;
// The largest per-row sum an i32 accumulator must hold is the VNNI kernel's biased dot,
// 255 * 127 * D: 2.12e9 at D = 65,536 against i32::MAX = 2.147e9, about 1.2% headroom.
// Above this dimension search uses the certified FP32 or FP64 paths instead of int8.
const INT8_MAX_DIMENSION: usize = 65_536;
// The v2 paper's route switched to FP64 accumulation above this many eligible rows.
const LEGACY_CERTIFIED_FP32_MAX_ROWS: usize = 4_096;
// Eligible rows times dimension each scan thread must have before `Auto` adds it. On a 12-thread
// i5-13420H, waking the whole pool costs about 25 us, and one thread per 2^18 (about 680 rows at
// D=384) broke even near E=700 and won from E=1,500 (examples/cpu_cliff_bench.rs).
const PARALLEL_MIN_WORK_PER_THREAD: usize = 1 << 18;
// The int8 pass does about a quarter of the work per row, so a thread must own more rows before
// waking it pays. Measured on a 4-vCPU Xeon (AVX-512 VNNI, D=256): splitting 2,897 rows over two
// threads lost to one thread; 29k rows over three won (examples/exact_bench.rs, results/exact.jsonl).
const PARALLEL_MIN_WORK_PER_THREAD_INT8: usize = 1 << 21;
/// Rows whose codes a batch scan keeps hot while every query passes over them.
/// A timestamp range yielding more than `rows / divisor` slots switches to a sequential scan.
const RANGE_SCAN_PROBE_DIVISOR: usize = 32;

/// Report the optimized exact distance implementation selected on this CPU.
pub fn cpu_distance_path() -> CpuDistancePath {
    cpu_distance_path_for_eligible_count(0)
}

/// Report the exact distance implementation `search` selects for this many eligible rows,
/// assuming a dimension the int8 and FP32 screens accept. Use [`cpu_distance_path_for`] when
/// the dimension is known.
pub fn cpu_distance_path_for_eligible_count(eligible_rows: usize) -> CpuDistancePath {
    cpu_distance_path_for(eligible_rows, 0)
}

/// Report the exact distance implementation `search` selects for this many eligible rows of
/// this dimension. It mirrors the gates in the scan: int8 only up to `INT8_MAX_DIMENSION`,
/// FP32 only while its error bound exists, otherwise the FP64 reference kernels.
pub fn cpu_distance_path_for(eligible_rows: usize, dimension: usize) -> CpuDistancePath {
    if fp32_dot_error_bound(dimension).is_none() {
        return reference_cpu_distance_path();
    }
    if dimension <= INT8_MAX_DIMENSION
        && eligible_rows >= int8_min_rows()
        && let Some((isa, _)) = int8_dot_implementation()
    {
        return match isa {
            int8::Isa::Avx512Vnni => CpuDistancePath::Int8Avx512VnniCertified,
            int8::Isa::Avx2 => CpuDistancePath::Int8Avx2Certified,
            int8::Isa::Neon => CpuDistancePath::Int8NeonCertified,
            int8::Isa::Portable => CpuDistancePath::Int8PortableCertified,
        };
    }
    #[cfg(target_arch = "aarch64")]
    {
        CpuDistancePath::Fp32NeonCertified
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            return CpuDistancePath::Fp32Avx2FmaCertified;
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") {
            return CpuDistancePath::Fp32Avx2Certified;
        }
        reference_cpu_distance_path()
    }
}

fn reference_cpu_distance_path() -> CpuDistancePath {
    #[cfg(target_arch = "aarch64")]
    {
        CpuDistancePath::Neon
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            return CpuDistancePath::Avx2Fma;
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") {
            return CpuDistancePath::Avx2;
        }
        CpuDistancePath::Scalar
    }
}

fn dot_implementation() -> fn(&[f32], &[f32]) -> f64 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if reference_cpu_distance_path() == CpuDistancePath::Avx2Fma {
        // SAFETY: selected only after runtime AVX2 and FMA detection.
        return |left, right| unsafe { dot_avx2_fma(left, right) };
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if reference_cpu_distance_path() == CpuDistancePath::Avx2 {
        // SAFETY: selected only after runtime AVX2 detection. Both input lengths
        // are validated against the store dimension before this function is used.
        return |left, right| unsafe { dot_avx2(left, right) };
    }
    #[cfg(target_arch = "aarch64")]
    if reference_cpu_distance_path() == CpuDistancePath::Neon {
        // SAFETY: NEON is part of the AArch64 baseline. Input lengths are
        // validated against the store dimension before this function is used.
        return |left, right| unsafe { dot_neon(left, right) };
    }
    dot_scalar
}

type Fp32Dot = fn(&[f32], &[f32]) -> f32;

/// The int8 first-pass kernel for this CPU. Every target has one; the portable kernel is plain
/// integer arithmetic the compiler vectorizes for the target's SIMD baseline.
/// One query's side of the certified int8 first pass. `quantize_into` gives
/// `|q.x - sq*sx*dot| <= sq*sx/2*|cq|_1 + sq/2*|x|_1`, so a row can reach the top k only if
/// `sx * (sq*dot + a) + b*|x|_1 >= 1 - cutoff`, with `a = sq*|cq|_1/2` and `b = sq/2` padded by
/// 1.0001 and the threshold by 1.1e-6 for f64 rounding (the integer dot itself is exact).
struct Int8Query {
    codes: int8::QueryCodes,
    scale: f64,
    a: f64,
    b: f64,
}

impl Int8Query {
    fn new(query: &[f32], stride: usize) -> Self {
        let mut codes = Vec::with_capacity(stride);
        let scale = f64::from(quantize_into(query, stride, &mut codes).scale);
        let code_l1 = codes.iter().map(|&code| f64::from(code).abs()).sum::<f64>();
        Self {
            codes: int8::QueryCodes::new(codes),
            scale,
            a: 1.0001 * scale * 0.5 * code_l1,
            b: 1.0001 * scale * 0.5,
        }
    }

    /// Upper bound on the row's true cosine similarity to the query.
    #[inline(always)]
    fn upper(&self, dot: i32, row: CodeScale) -> f64 {
        f64::from(row.scale) * (self.scale * f64::from(dot) + self.a) + self.b * f64::from(row.l1)
    }
}

/// Lanes of an interleaved block whose upper bound may reach `threshold`, as a bit mask.
///
/// A branch-free f32 screen over all lanes. Its threshold sits 1e-5 below the f64 one. Converting
/// a dot to f32 is not exact once D > 1040 (dots reach 127 * 127 * D), but every term of the bound
/// is O(1) after scaling, so the handful of f32 roundings adds at most about 1e-6, well inside the
/// 1e-5 margin. The screen therefore never drops a row the f64 test in `Int8Query::upper` would
/// keep; the few rows it passes get that test.
#[inline(always)]
fn screen_block(
    query: &Int8Query,
    dots: &[i32; int8::BLOCK_ROWS],
    row_scale: &[f32; int8::BLOCK_ROWS],
    row_l1: &[f32; int8::BLOCK_ROWS],
    threshold: f64,
) -> u32 {
    let screen = (threshold - 1e-5) as f32;
    let (scale, a, b) = (query.scale as f32, query.a as f32, query.b as f32);
    let mut hits = 0u32;
    for lane in 0..int8::BLOCK_ROWS {
        let upper = row_scale[lane] * (scale * dots[lane] as f32 + a) + b * row_l1[lane];
        hits |= u32::from(upper >= screen) << lane;
    }
    hits
}

/// The scales and L1 norms of a block's rows as separate arrays, and a mask of the lanes `run`
/// covers, for `screen_block`.
fn block_screen_inputs(
    run: &[u32],
    scales: &[CodeScale],
) -> (u32, u32, [f32; int8::BLOCK_ROWS], [f32; int8::BLOCK_ROWS]) {
    let first = run[0] - run[0] % BLOCK_SPAN as u32;
    let lanes = run
        .iter()
        .fold(0u32, |lanes, &slot| lanes | 1 << (slot - first));
    let mut row_scale = [0.0f32; int8::BLOCK_ROWS];
    let mut row_l1 = [0.0f32; int8::BLOCK_ROWS];
    for (lane, scale) in scales.iter().enumerate() {
        row_scale[lane] = scale.scale;
        row_l1[lane] = scale.l1;
    }
    (first, lanes, row_scale, row_l1)
}

/// The similarity a row's upper bound must reach to possibly enter `best`.
#[inline(always)]
fn int8_threshold(best: &TopK) -> f64 {
    best.cutoff()
        .map_or(f64::NEG_INFINITY, |cutoff| 1.0 - 1.1e-6 - f64::from(cutoff))
}

#[inline(always)]
fn prefetch(pointer: *const i8) {
    #[cfg(target_arch = "x86_64")]
    #[allow(unused_unsafe)]
    // SAFETY: a prefetch is only a hint; it never faults, even on an invalid address.
    unsafe {
        std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(pointer);
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = pointer;
}

/// Rows ahead a sparse int8 scan prefetches.
const PREFETCH_ROWS: usize = 8;

fn int8_dot_implementation() -> Option<(int8::Isa, int8::BlockKernel)> {
    Some(int8::select())
}

/// Rows per code block as slots see it: a whole kernel block, or the whole chunk when a chunk is
/// smaller (only under test). Both are powers of two, so blocks never straddle chunks.
const BLOCK_SPAN: usize = if CHUNK_ROWS < int8::BLOCK_ROWS {
    CHUNK_ROWS
} else {
    int8::BLOCK_ROWS
};

/// Split ascending slots into runs that share one code block.
fn block_runs(slots: &[u32]) -> impl Iterator<Item = &[u32]> {
    slots.chunk_by(|a, b| *a as usize / BLOCK_SPAN == *b as usize / BLOCK_SPAN)
}

/// Row code sums of one block, zero for lanes past the block's last row.
fn block_sums(scales: &[CodeScale]) -> [i32; int8::BLOCK_ROWS] {
    let mut sums = [0; int8::BLOCK_ROWS];
    for (sum, scale) in sums.iter_mut().zip(scales) {
        *sum = scale.sum;
    }
    sums
}

#[cfg(test)]
thread_local! {
    /// Test switches: pretend this CPU has no FP32 screen, and count FP64 reference scans.
    static NO_FP32_SCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static REFERENCE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn fp32_dot_implementation() -> Option<Fp32Dot> {
    #[cfg(test)]
    if NO_FP32_SCREEN.get() {
        return None;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if cpu_distance_path() == CpuDistancePath::Fp32Avx2FmaCertified {
        // SAFETY: selected only after runtime AVX2 and FMA detection.
        return Some(|left, right| unsafe { dot_f32_avx2_fma(left, right) });
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if cpu_distance_path() == CpuDistancePath::Fp32Avx2Certified {
        // SAFETY: selected only after runtime AVX2 detection.
        return Some(|left, right| unsafe { dot_f32_avx2(left, right) });
    }
    #[cfg(target_arch = "aarch64")]
    if cpu_distance_path() == CpuDistancePath::Fp32NeonCertified {
        // SAFETY: NEON is part of the AArch64 baseline.
        return Some(|left, right| unsafe { dot_f32_neon(left, right) });
    }
    None
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_f32_neon(left: &[f32], right: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    debug_assert_eq!(left.len(), right.len());
    // SAFETY: every load reads four floats inside both slices.
    unsafe {
        let (mut s0, mut s1, mut s2, mut s3) = (
            vdupq_n_f32(0.0),
            vdupq_n_f32(0.0),
            vdupq_n_f32(0.0),
            vdupq_n_f32(0.0),
        );
        let wide = left.len() / 16 * 16;
        let (a, b) = (left.as_ptr(), right.as_ptr());
        for offset in (0..wide).step_by(16) {
            s0 = vfmaq_f32(s0, vld1q_f32(a.add(offset)), vld1q_f32(b.add(offset)));
            s1 = vfmaq_f32(
                s1,
                vld1q_f32(a.add(offset + 4)),
                vld1q_f32(b.add(offset + 4)),
            );
            s2 = vfmaq_f32(
                s2,
                vld1q_f32(a.add(offset + 8)),
                vld1q_f32(b.add(offset + 8)),
            );
            s3 = vfmaq_f32(
                s3,
                vld1q_f32(a.add(offset + 12)),
                vld1q_f32(b.add(offset + 12)),
            );
        }
        let end = left.len() / 4 * 4;
        for offset in (wide..end).step_by(4) {
            s0 = vfmaq_f32(s0, vld1q_f32(a.add(offset)), vld1q_f32(b.add(offset)));
        }
        vaddvq_f32(vaddq_f32(vaddq_f32(s0, s1), vaddq_f32(s2, s3)))
            + left[end..]
                .iter()
                .zip(&right[end..])
                .map(|(&x, &y)| x * y)
                .sum::<f32>()
    }
}

/// Conservative absolute error bound for a float32 dot of unit-normalized inputs.
///
/// Four times Higham's gamma bound covers lane-wise accumulation, horizontal reduction,
/// normalization rounding, and the final distance subtraction. If the bound would become too
/// loose, the caller uses the FP64 reference route instead.
fn fp32_dot_error_bound(dimension: usize) -> Option<f32> {
    let scaled_epsilon = dimension as f64 * f64::from(f32::EPSILON);
    if scaled_epsilon >= 0.25 {
        return None;
    }
    Some((4.0 * scaled_epsilon / (1.0 - scaled_epsilon) * 1.001) as f32)
}

fn dot_scalar(left: &[f32], right: &[f32]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(&a, &b)| f64::from(a) * f64::from(b))
        .sum()
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn dot_avx2(left: &[f32], right: &[f32]) -> f64 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    debug_assert_eq!(left.len(), right.len());
    let mut low_sum = _mm256_setzero_pd();
    let mut high_sum = _mm256_setzero_pd();
    let end = left.len() / 8 * 8;
    for offset in (0..end).step_by(8) {
        // SAFETY: each unaligned load stays within eight valid elements.
        let (a, b) = unsafe {
            (
                _mm256_loadu_ps(left.as_ptr().add(offset)),
                _mm256_loadu_ps(right.as_ptr().add(offset)),
            )
        };
        low_sum = _mm256_add_pd(
            low_sum,
            _mm256_mul_pd(
                _mm256_cvtps_pd(_mm256_castps256_ps128(a)),
                _mm256_cvtps_pd(_mm256_castps256_ps128(b)),
            ),
        );
        high_sum = _mm256_add_pd(
            high_sum,
            _mm256_mul_pd(
                _mm256_cvtps_pd(_mm256_extractf128_ps::<1>(a)),
                _mm256_cvtps_pd(_mm256_extractf128_ps::<1>(b)),
            ),
        );
    }
    let mut lanes = [0.0; 4];
    // SAFETY: lanes has room for all four doubles and unaligned stores are allowed.
    unsafe { _mm256_storeu_pd(lanes.as_mut_ptr(), _mm256_add_pd(low_sum, high_sum)) };
    lanes.iter().sum::<f64>() + dot_scalar(&left[end..], &right[end..])
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn dot_f32_avx2(left: &[f32], right: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    debug_assert_eq!(left.len(), right.len());
    // Four independent accumulators hide the add latency; one chain would serialize every lane.
    let step = |acc: __m256, offset: usize| {
        // SAFETY: callers pass offsets with eight valid elements in both inputs.
        let (a, b) = unsafe {
            (
                _mm256_loadu_ps(left.as_ptr().add(offset)),
                _mm256_loadu_ps(right.as_ptr().add(offset)),
            )
        };
        _mm256_add_ps(acc, _mm256_mul_ps(a, b))
    };
    let (mut s0, mut s1, mut s2, mut s3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    let wide = left.len() / 32 * 32;
    for offset in (0..wide).step_by(32) {
        s0 = step(s0, offset);
        s1 = step(s1, offset + 8);
        s2 = step(s2, offset + 16);
        s3 = step(s3, offset + 24);
    }
    let end = left.len() / 8 * 8;
    for offset in (wide..end).step_by(8) {
        s0 = step(s0, offset);
    }
    let sum = _mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3));
    let mut lanes = [0.0; 8];
    // SAFETY: lanes has room for all eight floats and unaligned stores are allowed.
    unsafe { _mm256_storeu_ps(lanes.as_mut_ptr(), sum) };
    lanes.iter().sum::<f32>()
        + left[end..]
            .iter()
            .zip(&right[end..])
            .map(|(&a, &b)| a * b)
            .sum::<f32>()
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_avx2_fma(left: &[f32], right: &[f32]) -> f64 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    debug_assert_eq!(left.len(), right.len());
    let mut low_sum = _mm256_setzero_pd();
    let mut high_sum = _mm256_setzero_pd();
    let end = left.len() / 8 * 8;
    for offset in (0..end).step_by(8) {
        // SAFETY: each unaligned load stays within eight valid elements.
        let (a, b) = unsafe {
            (
                _mm256_loadu_ps(left.as_ptr().add(offset)),
                _mm256_loadu_ps(right.as_ptr().add(offset)),
            )
        };
        low_sum = _mm256_fmadd_pd(
            _mm256_cvtps_pd(_mm256_castps256_ps128(a)),
            _mm256_cvtps_pd(_mm256_castps256_ps128(b)),
            low_sum,
        );
        high_sum = _mm256_fmadd_pd(
            _mm256_cvtps_pd(_mm256_extractf128_ps::<1>(a)),
            _mm256_cvtps_pd(_mm256_extractf128_ps::<1>(b)),
            high_sum,
        );
    }
    let mut lanes = [0.0; 4];
    // SAFETY: lanes has room for all four doubles and unaligned stores are allowed.
    unsafe { _mm256_storeu_pd(lanes.as_mut_ptr(), _mm256_add_pd(low_sum, high_sum)) };
    lanes.iter().sum::<f64>() + dot_scalar(&left[end..], &right[end..])
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_f32_avx2_fma(left: &[f32], right: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    debug_assert_eq!(left.len(), right.len());
    // Four independent accumulators hide the FMA latency; one chain would serialize every lane.
    let step = |acc: __m256, offset: usize| {
        // SAFETY: callers pass offsets with eight valid elements in both inputs.
        let (a, b) = unsafe {
            (
                _mm256_loadu_ps(left.as_ptr().add(offset)),
                _mm256_loadu_ps(right.as_ptr().add(offset)),
            )
        };
        _mm256_fmadd_ps(a, b, acc)
    };
    let (mut s0, mut s1, mut s2, mut s3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    let wide = left.len() / 32 * 32;
    for offset in (0..wide).step_by(32) {
        s0 = step(s0, offset);
        s1 = step(s1, offset + 8);
        s2 = step(s2, offset + 16);
        s3 = step(s3, offset + 24);
    }
    let end = left.len() / 8 * 8;
    for offset in (wide..end).step_by(8) {
        s0 = step(s0, offset);
    }
    let sum = _mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3));
    let mut lanes = [0.0; 8];
    // SAFETY: lanes has room for all eight floats and unaligned stores are allowed.
    unsafe { _mm256_storeu_ps(lanes.as_mut_ptr(), sum) };
    lanes.iter().sum::<f32>()
        + left[end..]
            .iter()
            .zip(&right[end..])
            .map(|(&a, &b)| a.mul_add(b, 0.0))
            .sum::<f32>()
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_neon(left: &[f32], right: &[f32]) -> f64 {
    use std::arch::aarch64::*;
    // SAFETY: the function requires NEON and every load stays within the input.
    unsafe {
        debug_assert_eq!(left.len(), right.len());
        let mut low = vdupq_n_f64(0.0);
        let mut high = vdupq_n_f64(0.0);
        let end = left.len() / 4 * 4;
        for offset in (0..end).step_by(4) {
            let a = vld1q_f32(left.as_ptr().add(offset));
            let b = vld1q_f32(right.as_ptr().add(offset));
            low = vaddq_f64(
                low,
                vmulq_f64(vcvt_f64_f32(vget_low_f32(a)), vcvt_f64_f32(vget_low_f32(b))),
            );
            high = vaddq_f64(high, vmulq_f64(vcvt_high_f64_f32(a), vcvt_high_f64_f32(b)));
        }
        vaddvq_f64(vaddq_f64(low, high)) + dot_scalar(&left[end..], &right[end..])
    }
}

/// One canonical row decoded from durable storage.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct RestoredRecord {
    pub id: u64,
    pub user_id: u64,
    pub timestamp: i64,
    pub vector: Vec<f32>,
    pub live: bool,
}

/// Validate and unit-normalize a vector using a float64 norm accumulator.
pub fn normalize_vector(vector: &[f32], dimension: usize) -> Result<Vec<f32>, Error> {
    if vector.len() != dimension {
        return Err(Error::DimensionMismatch {
            expected: dimension,
            actual: vector.len(),
        });
    }
    let mut out = Vec::with_capacity(dimension);
    normalize_into(vector, &mut out)?;
    Ok(out)
}

/// Append `vector / |vector|` (norm in FP64) to `out`; the same arithmetic as `normalize_vector`.
fn normalize_into(vector: &[f32], out: &mut Vec<f32>) -> Result<(), Error> {
    if vector.iter().any(|value| !value.is_finite()) {
        return Err(Error::NonFiniteVector);
    }
    let norm = vector
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Err(Error::ZeroNormVector);
    }
    out.extend(vector.iter().map(|value| (*value as f64 / norm) as f32));
    Ok(())
}

/// Intra-query scan parallelism on a persistent std-only thread pool.
///
/// Workers are spawned once, on first use, and live for the process. Targets that cannot spawn
/// threads (such as wasm32) get zero workers and run every part on the caller.
mod pool {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::{Arc, Mutex, OnceLock, mpsc};

    type Job = Box<dyn FnOnce() + Send + 'static>;

    struct Pool {
        queue: mpsc::Sender<Job>,
        workers: usize,
    }

    fn pool() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(|| {
            let wanted = std::thread::available_parallelism()
                .map_or(1, |threads| threads.get())
                .saturating_sub(1);
            let (queue, jobs) = mpsc::channel::<Job>();
            let jobs = Arc::new(Mutex::new(jobs));
            let workers = (0..wanted)
                .filter(|index| {
                    let jobs = Arc::clone(&jobs);
                    std::thread::Builder::new()
                        .name(format!("qenlo-scan-{index}"))
                        .spawn(move || {
                            loop {
                                let job = jobs.lock().unwrap_or_else(|e| e.into_inner()).recv();
                                let Ok(job) = job else { return };
                                // Jobs catch their own panics and send them to the caller; this
                                // second catch only keeps the worker alive.
                                let _ = catch_unwind(AssertUnwindSafe(job));
                            }
                        })
                        .is_ok()
                })
                .count();
            Pool { queue, workers }
        })
    }

    /// Threads available to one query: the caller plus every pool worker.
    pub(crate) fn threads() -> usize {
        pool().workers + 1
    }

    /// Run `task(part)` for every part and return the results in part order.
    ///
    /// Part 0 runs on the caller; the rest run on pool workers.
    pub(crate) fn run<T: Send>(parts: usize, task: &(dyn Fn(usize) -> T + Sync)) -> Vec<T> {
        if parts <= 1 {
            return (0..parts).map(task).collect();
        }
        let (sender, results) = mpsc::channel::<(usize, std::thread::Result<T>)>();
        for part in 1..parts {
            let sender = sender.clone();
            let job: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
                // Send the panic payload too, so the caller re-raises the worker's own message.
                let _ = sender.send((part, catch_unwind(AssertUnwindSafe(|| task(part)))));
            });
            // SAFETY: only the lifetime is erased. This function does not return or unwind until
            // `results` disconnects, which happens only once every job has dropped its sender by
            // finishing or unwinding, so no job outlives the borrows it captures. A job the queue
            // rejects is dropped here, before that wait.
            let job: Job = unsafe { std::mem::transmute(job) };
            let _ = pool().queue.send(job);
        }
        drop(sender);
        let first = catch_unwind(AssertUnwindSafe(|| task(0)));
        let mut slots: Vec<Option<std::thread::Result<T>>> = (0..parts).map(|_| None).collect();
        for (part, result) in results {
            slots[part] = Some(result);
        }
        slots[0] = Some(first);
        slots
            .into_iter()
            .map(|slot| {
                match slot
                    .expect("a qenlo scan part was dropped before it ran (the pool queue closed)")
                {
                    Ok(value) => value,
                    Err(panic) => resume_unwind(panic),
                }
            })
            .collect()
    }
}

fn validate_stored_vector(vector: &[f32], dimension: usize) -> Result<(), Error> {
    if vector.len() != dimension {
        return Err(Error::DimensionMismatch {
            expected: dimension,
            actual: vector.len(),
        });
    }
    if vector.iter().any(|value| !value.is_finite()) {
        return Err(Error::NonFiniteVector);
    }
    if vector.iter().all(|value| *value == 0.0) {
        return Err(Error::ZeroNormVector);
    }
    // Preserve the stored f32 bytes, but do not let restoration bypass the
    // invariant used by cosine scoring (1 - dot). Allow normalization rounding.
    let norm_squared: f64 = vector.iter().map(|&value| f64::from(value).powi(2)).sum();
    if (norm_squared - 1.0).abs() > 1e-5 {
        return Err(Error::NonUnitStoredVector);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> CoreStore {
        let mut store = CoreStore::new(2).unwrap();
        store.add(30, 7, i64::MIN, [1.0, 0.0]).unwrap();
        store.add(10, 7, 0, [0.0, 2.0]).unwrap();
        store.add(20, 8, i64::MAX, [1.0, 1.0]).unwrap();
        store
    }

    #[test]
    fn validates_and_normalizes_vectors() {
        let mut store = CoreStore::new(2).unwrap();
        assert_eq!(
            store.add(1, 1, 1, [1.0]),
            Err(Error::DimensionMismatch {
                expected: 2,
                actual: 1
            })
        );
        assert_eq!(
            store.add(1, 1, 1, [f32::NAN, 0.0]),
            Err(Error::NonFiniteVector)
        );
        assert_eq!(store.add(1, 1, 1, [0.0, 0.0]), Err(Error::ZeroNormVector));
        let slot = store.add(1, 1, 1, [3.0, 4.0]).unwrap();
        assert_eq!(store.record(slot).unwrap().vector(), &[0.6, 0.8]);
        assert_eq!(store.add(1, 2, 2, [1.0, 0.0]), Err(Error::DuplicateId(1)));
    }

    #[test]
    fn timestamp_range_is_lower_inclusive_upper_exclusive_at_extremes() {
        let store = store();
        let min_only = Predicate::new(None, TimestampRange::new(Some(i64::MIN), Some(0)));
        assert_eq!(store.filter(&min_only), vec![0]);
        let through_zero = Predicate::new(None, TimestampRange::new(Some(0), Some(i64::MAX)));
        assert_eq!(store.filter(&through_zero), vec![1]);
        let max_only = Predicate::new(None, TimestampRange::new(Some(i64::MAX), None));
        assert_eq!(store.filter(&max_only), vec![2]);
        assert!(
            store
                .filter(&Predicate::new(None, TimestampRange::new(Some(1), Some(1))))
                .is_empty()
        );
    }

    #[test]
    fn timestamp_ranges_match_brute_force_on_index_and_scan_paths() {
        let rows = 1_000_u64;
        let mut store = CoreStore::new(2).unwrap();
        for id in 0..rows {
            // Scrambled, partly duplicated timestamps plus both i64 extremes.
            let timestamp = match id {
                0 => i64::MIN,
                1 => i64::MAX,
                _ => (id * 7_919 % 500) as i64 - 250,
            };
            store.add(id, id % 3, timestamp, [1.0, id as f32]).unwrap();
        }
        for id in (0..rows).step_by(7) {
            store.delete(id).unwrap();
        }
        let brute = |range: TimestampRange| -> Vec<u32> {
            store
                .records()
                .filter(|(_, record)| record.is_live() && range.contains(record.timestamp()))
                .map(|(slot, _)| slot)
                .collect()
        };
        let bounds = [
            None,
            Some(i64::MIN),
            Some(-250),
            Some(-248),
            Some(-10),
            Some(0),
            Some(245),
            Some(i64::MAX),
        ];
        let mut index_path = false;
        let mut scan_path = false;
        for lower in bounds {
            for upper in bounds {
                let range = TimestampRange::new(lower, upper);
                let expected = if range.is_empty() {
                    Vec::new()
                } else {
                    brute(range)
                };
                // Probe limit is rows / RANGE_SCAN_PROBE_DIVISOR for this store.
                let probe_limit = store.rows.len() / RANGE_SCAN_PROBE_DIVISOR;
                index_path |= !expected.is_empty() && expected.len() <= probe_limit;
                scan_path |= expected.len() > probe_limit;
                assert_eq!(
                    store.filter(&Predicate::new(None, range)),
                    expected,
                    "{range:?}"
                );
                assert_eq!(
                    store.filter_count(&Predicate::new(None, range)),
                    expected.len(),
                    "{range:?}"
                );
            }
        }
        assert!(
            index_path && scan_path,
            "both materialization paths must be exercised"
        );
    }

    #[test]
    fn parallel_batch_ingest_matches_row_by_row_adds() {
        let (dimension, rows) = (37, PARALLEL_PREPARE_MIN_ADDS + 777);
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / 16_777_216.0 - 0.5
        };
        let data: Vec<f32> = (0..rows * dimension).map(|_| next()).collect();
        let mut one = CoreStore::new(dimension).unwrap();
        for row in 0..rows {
            let vector = &data[row * dimension..(row + 1) * dimension];
            one.add(row as u64, row as u64 % 7, row as i64, vector)
                .unwrap();
        }
        let batch: Vec<Mutation> = (0..rows)
            .map(|row| Mutation::Add {
                id: row as u64,
                user_id: row as u64 % 7,
                timestamp: row as i64,
                vector: &data[row * dimension..(row + 1) * dimension],
            })
            .collect();
        let mut bulk = CoreStore::new(dimension).unwrap();
        let prepared = bulk.prepare(&batch).unwrap();
        bulk.apply_prepared(prepared).unwrap();
        for slot in 0..rows as u32 {
            assert_eq!(one.row(slot), bulk.row(slot));
            assert_eq!(one.code_row(slot).0, bulk.code_row(slot).0);
        }
        for query in data.chunks_exact(dimension).take(5) {
            let predicate = Predicate::new(Some(3), TimestampRange::ALL);
            assert_eq!(
                one.search(query, &predicate, 10).unwrap(),
                bulk.search(query, &predicate, 10).unwrap()
            );
        }
        // A batch prepared before another change is refused, not applied.
        let stale = bulk
            .prepare(&[Mutation::Add {
                id: 1 << 40,
                user_id: 0,
                timestamp: 0,
                vector: &data[..dimension],
            }])
            .unwrap();
        bulk.delete(0).unwrap();
        assert_eq!(bulk.apply_prepared(stale), Err(Error::StalePreparedBatch));
    }

    #[test]
    fn prepared_batch_applies_only_to_the_store_that_prepared_it() {
        let vector = [1.0_f32, 0.0];
        let add = |id| Mutation::Add {
            id,
            user_id: 0,
            timestamp: 0,
            vector: &vector,
        };
        let mut first = CoreStore::new(2).unwrap();
        let mut second = CoreStore::new(2).unwrap();
        first.apply_batch(&[add(1)]).unwrap();
        second.apply_batch(&[add(2)]).unwrap();
        // Same generation, different store: refused before any mutation.
        let batch = first.prepare(&[add(3), Mutation::Delete(1)]).unwrap();
        assert_eq!(second.apply_prepared(batch), Err(Error::StalePreparedBatch));
        assert_eq!(second.len(), 1);
        // A clone is a separate writable store.
        let mut copy = first.clone();
        let batch = first.prepare(&[add(4)]).unwrap();
        assert_eq!(copy.apply_prepared(batch), Err(Error::StalePreparedBatch));
        let batch = copy.prepare(&[add(4)]).unwrap();
        copy.apply_prepared(batch).unwrap();
        assert_eq!(copy.len(), 2);
    }

    #[test]
    fn filter_count_matches_materialization_for_user_and_timestamp_predicates() {
        let mut store = CoreStore::new(2).unwrap();
        for id in 0..257_u64 {
            store
                .add(
                    id,
                    id % 11,
                    (id.wrapping_mul(97) % 401) as i64 - 200,
                    [1.0, 0.5],
                )
                .unwrap();
        }
        for id in (0..257_u64).step_by(5) {
            store.delete(id).unwrap();
        }

        let bounds = [
            None,
            Some(i64::MIN),
            Some(-200),
            Some(-37),
            Some(0),
            Some(199),
            Some(i64::MAX),
        ];
        for user_id in (0..11).map(Some).chain([None]) {
            for lower in bounds {
                for upper in bounds {
                    let predicate = Predicate::new(user_id, TimestampRange::new(lower, upper));
                    assert_eq!(
                        store.filter_count(&predicate),
                        store.filter(&predicate).len()
                    );
                }
            }
        }
    }

    #[test]
    fn predicate_clauses_are_joined_by_and() {
        let store = store();
        let predicate = Predicate::new(Some(7), TimestampRange::new(Some(0), None));
        assert_eq!(store.filter(&predicate), vec![1]);
    }

    #[test]
    fn compiled_rows_match_filter_search_and_fail_closed_when_stale() {
        let mut store = store();
        let predicate = Predicate::new(Some(7), TimestampRange::ALL);
        let rows = store.filter(&predicate);
        assert_eq!(
            store.search([1.0, 0.0], &predicate, 2).unwrap(),
            store.search_rows([1.0, 0.0], &predicate, &rows, 2).unwrap()
        );
        store.delete(30).unwrap();
        assert_eq!(
            store.search_rows([1.0, 0.0], &predicate, &rows, 2),
            Err(Error::InvalidEligibleRow(rows[0]))
        );
    }

    #[test]
    fn exact_search_breaks_computed_distance_ties_by_id() {
        let mut store = CoreStore::new(2).unwrap();
        store.add(9, 1, 0, [1.0, 0.0]).unwrap();
        store.add(2, 1, 0, [1.0, 0.0]).unwrap();
        let output = store.search([1.0, 0.0], &Predicate::ALL, 2).unwrap();
        assert_eq!(
            output.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
            vec![2, 9]
        );
        assert_eq!(output.evaluated_rows, 2);
    }

    #[test]
    fn deletion_is_immediate_and_slots_are_not_reused() {
        let mut store = store();
        let generation = store.generation();
        store.delete(10).unwrap();
        assert_eq!(store.generation(), generation + 1);
        assert_eq!(store.live_len(), 2);
        assert!(store.record(1).is_some_and(|record| !record.is_live()));
        assert!(!store.filter(&Predicate::ALL).contains(&1));
        assert_eq!(store.delete(10), Err(Error::AlreadyDeleted(10)));
        assert_eq!(store.add(10, 7, 1, [1.0, 0.0]), Err(Error::DuplicateId(10)));
        assert_eq!(store.add(40, 7, 1, [1.0, 0.0]).unwrap(), 3);
    }

    #[test]
    fn compaction_drops_deleted_rows_and_frees_their_ids() {
        let mut store = store();
        store.delete(10).unwrap();
        let before = store.search([1.0, 0.0], &Predicate::ALL, 10).unwrap();
        let compacted = store.compacted().unwrap();
        assert_eq!(compacted.generation(), store.generation() + 1);
        assert_eq!((compacted.len(), compacted.live_len()), (2, 2));
        assert!(compacted.get(10).is_none());
        let after = compacted.search([1.0, 0.0], &Predicate::ALL, 10).unwrap();
        assert_eq!(
            after
                .hits
                .iter()
                .map(|hit| (hit.id, hit.distance))
                .collect::<Vec<_>>(),
            before
                .hits
                .iter()
                .map(|hit| (hit.id, hit.distance))
                .collect::<Vec<_>>()
        );
        for (_, record) in store.records().filter(|(_, record)| record.is_live()) {
            let copy = compacted.get(record.id()).unwrap();
            assert_eq!(
                (copy.user_id(), copy.timestamp(), copy.vector()),
                (record.user_id(), record.timestamp(), record.vector())
            );
        }
        let mut compacted = compacted;
        compacted.add(10, 7, 1, [1.0, 0.0]).unwrap();
        assert_eq!(compacted.live_len(), 3);
    }

    #[test]
    fn search_handles_no_matches_fewer_than_k_and_invalid_k() {
        let store = store();
        let none = Predicate::new(Some(999), TimestampRange::ALL);
        assert_eq!(
            store.search([1.0, 0.0], &none, 10).unwrap(),
            SearchOutput::default()
        );
        let one = Predicate::new(Some(8), TimestampRange::ALL);
        assert_eq!(store.search([1.0, 0.0], &one, 10).unwrap().hits.len(), 1);
        assert_eq!(
            store.search([1.0, 0.0], &Predicate::ALL, 0),
            Err(Error::InvalidK(0))
        );
        assert_eq!(
            store.search([1.0, 0.0], &Predicate::ALL, 65),
            Err(Error::InvalidK(65))
        );
    }

    #[test]
    fn bounded_selection_orders_ties_for_every_supported_k() {
        let mut store = CoreStore::new(7).unwrap();
        for id in (0..100).rev() {
            store.add(id, 1, 0, [1.0; 7]).unwrap();
        }
        store.delete(0).unwrap();
        for k in 1..=64 {
            let output = store.search([1.0; 7], &Predicate::ALL, k).unwrap();
            assert_eq!(
                output.hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
                (1..=k as u64).collect::<Vec<_>>()
            );
            assert_eq!(output.evaluated_rows, 99);
        }
    }

    #[test]
    fn runtime_distance_agrees_with_scalar_including_vector_remainders() {
        for dimension in [1, 2, 3, 4, 7, 16, 31, 384, 768] {
            let left: Vec<_> = (0..dimension)
                .map(|i| ((i * 17 % 31) as f32 - 15.0) / 16.0)
                .collect();
            let right: Vec<_> = (0..dimension)
                .map(|i| ((i * 11 % 37) as f32 - 17.0) / 32.0)
                .collect();
            assert!(
                (dot_implementation()(&left, &right) - dot_scalar(&left, &right)).abs() < 1e-10
            );
        }
    }

    #[test]
    #[ignore = "timing probe, not a correctness test"]
    fn scan_cost_breakdown_probe() {
        // Release-only probe, in the production chunk layout:
        // RUSTFLAGS="--cfg qenlo_probe" cargo test --release -p qenlo-core scan_cost -- --ignored --nocapture
        let dimension: usize = std::env::var("PROBE_DIM").map_or(100, |v| v.parse().unwrap());
        let rows: usize = std::env::var("PROBE_ROWS").map_or(1_000_000, |v| v.parse().unwrap());
        let mut store = CoreStore::new(dimension).unwrap();
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f32 / (1u64 << 53) as f32 - 0.5
        };
        for id in 0..rows as u64 {
            let vector: Vec<f32> = (0..dimension).map(|_| next()).collect();
            store.add(id, id % 1000, id as i64, &vector).unwrap();
        }
        let query: Vec<f32> = (0..dimension).map(|_| next()).collect();
        let time = |label: &str, f: &mut dyn FnMut() -> usize| {
            let t = std::time::Instant::now();
            let mut sink = 0;
            for _ in 0..20 {
                sink += f();
            }
            println!(
                "{label}: {:.3} ms ({sink})",
                t.elapsed().as_secs_f64() * 1e3 / 20.0
            );
        };
        time("filter ALL", &mut || store.filter(&Predicate::ALL).len());
        let slots = store.filter(&Predicate::ALL);
        let normalized = normalize_vector(&query, dimension).unwrap();
        let mut codes = Vec::new();
        quantize_into(&normalized, store.code_stride, &mut codes);
        let codes = int8::QueryCodes::new(codes);
        let (_, kernel) = int8::select();
        time("block kernel only, all rows", &mut || {
            let mut acc = 0i64;
            for run in block_runs(&slots) {
                let (block, scales) = store.code_block(run[0]);
                let dots = kernel(&codes, block, &block_sums(scales));
                acc += i64::from(dots[0]);
            }
            acc as usize
        });
        time("search Int8 (1 thread)", &mut || {
            store
                .search_with_scan(&query, &Predicate::ALL, 10, ExactScan::Int8)
                .unwrap()
                .hits
                .len()
        });
        time("search Auto", &mut || {
            store
                .search(&query, &Predicate::ALL, 10)
                .unwrap()
                .hits
                .len()
        });
    }

    #[test]
    fn batch_search_matches_single_queries() {
        let dimension = 37;
        let mut store = CoreStore::new(dimension).unwrap();
        let mut state = 0x9e37_79b9_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f32 / (1u64 << 53) as f32 - 0.5
        };
        for id in 0..(INT8_MIN_ROWS as u64 + 777) {
            let vector: Vec<f32> = (0..dimension).map(|_| next()).collect();
            store.add(id, id % 7, id as i64, &vector).unwrap();
        }
        let queries: Vec<f32> = (0..(13 * dimension)).map(|_| next()).collect();
        for predicate in [
            Predicate::ALL,
            Predicate::new(None, TimestampRange::new(Some(100), Some(4_500))),
            Predicate::new(Some(3), TimestampRange::ALL),
        ] {
            for k in [1, 10, 64] {
                let batch = store.search_batch(&queries, &predicate, k).unwrap();
                assert_eq!(batch.len(), 13);
                for (query, got) in queries.chunks_exact(dimension).zip(&batch) {
                    let want = store.search_reference(query, &predicate, k).unwrap();
                    assert_eq!(got.hits, want.hits);
                }
            }
        }
        assert!(
            store
                .search_batch(&queries[..5], &Predicate::ALL, 10)
                .is_err()
        );
        assert!(
            store
                .search_batch(&[], &Predicate::ALL, 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn cpu_distance_route_switches_to_int8_at_its_threshold() {
        assert_eq!(
            cpu_distance_path_for_eligible_count(int8_min_rows() - 1),
            cpu_distance_path()
        );
        let large = cpu_distance_path_for_eligible_count(int8_min_rows());
        if int8_dot_implementation().is_some() {
            assert!(matches!(
                large,
                CpuDistancePath::Int8Avx2Certified
                    | CpuDistancePath::Int8Avx512VnniCertified
                    | CpuDistancePath::Int8NeonCertified
                    | CpuDistancePath::Int8PortableCertified
            ));
        } else {
            assert_eq!(large, cpu_distance_path());
        }
    }

    #[test]
    fn scan_pool_reraises_the_worker_panic_message() {
        if pool::threads() < 2 {
            return; // No pool worker on a one-thread host; part 1 would never run.
        }
        let caught = std::panic::catch_unwind(|| {
            pool::run(2, &|part| {
                assert!(part != 1, "part one failed on purpose");
                part
            })
        })
        .expect_err("a panicking part must fail the whole run");
        let message = caught
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| caught.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_default();
        assert!(message.contains("part one failed on purpose"), "{message}");
        // The pool still works after a panic.
        assert_eq!(pool::run(2, &|part| part * 10), vec![0, 10]);
    }

    #[test]
    fn cpu_distance_route_reports_the_dimension_gates() {
        let rows = int8_min_rows().max(1) * 4;
        // Above INT8_MAX_DIMENSION the scan skips int8 and screens with FP32.
        assert_eq!(
            cpu_distance_path_for(rows, INT8_MAX_DIMENSION + 1),
            cpu_distance_path_for(0, INT8_MAX_DIMENSION + 1)
        );
        assert!(!matches!(
            cpu_distance_path_for(rows, INT8_MAX_DIMENSION + 1),
            CpuDistancePath::Int8Avx2Certified
                | CpuDistancePath::Int8Avx512VnniCertified
                | CpuDistancePath::Int8NeonCertified
                | CpuDistancePath::Int8PortableCertified
        ));
        // Where the FP32 error bound no longer exists, only the FP64 reference kernels run.
        let huge = 1 << 22;
        assert!(fp32_dot_error_bound(huge).is_none());
        assert_eq!(
            cpu_distance_path_for(rows, huge),
            reference_cpu_distance_path()
        );
    }

    #[test]
    fn int8_scan_runs_without_an_fp32_screen() {
        // A CPU with int8 but no FP32 screen (x86-64 without AVX2) must still take the int8
        // route, not the FP64 reference scan, and return the same hits.
        let Some(_) = int8_dot_implementation() else {
            return;
        };
        let dimension = 8;
        let rows = int8_min_rows() + 17;
        let mut store = CoreStore::new(dimension).unwrap();
        for id in 0..rows as u64 {
            let vector: Vec<f32> = (0..dimension)
                .map(|i| ((id as usize * 31 + i * 7) % 23) as f32 - 11.0)
                .collect();
            store.add(id, 0, 0, &vector).unwrap();
        }
        let query = [0.5_f32, -1.0, 2.0, 0.25, -0.75, 1.5, -2.0, 1.0];
        let all = Predicate::ALL;
        let want = store.search_with_scan(query, &all, 10, ExactScan::Certified);
        NO_FP32_SCREEN.set(true);
        REFERENCE_SCANS.set(0);
        let got = store.search_with_scan(query, &all, 10, ExactScan::Int8);
        let auto = store.search_with_scan(query, &all, 10, ExactScan::Auto);
        let reference_scans = REFERENCE_SCANS.get();
        NO_FP32_SCREEN.set(false);
        assert_eq!(reference_scans, 0, "fell back to the FP64 reference scan");
        assert_eq!(got.unwrap().hits, want.as_ref().unwrap().hits);
        assert_eq!(auto.unwrap().hits, want.unwrap().hits);
    }

    #[test]
    fn malformed_queries_are_rejected_even_when_filter_is_empty() {
        let store = store();
        let none = Predicate::new(Some(999), TimestampRange::ALL);
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                store.search([value, 0.0], &none, 1),
                Err(Error::NonFiniteVector)
            );
        }
        assert_eq!(store.search([0.0; 2], &none, 1), Err(Error::ZeroNormVector));
        assert!(matches!(
            store.search([1.0], &none, 1),
            Err(Error::DimensionMismatch { .. })
        ));
    }

    #[test]
    fn streaming_restore_preserves_generation_and_propagates_decode_errors() {
        let row = RestoredRecord {
            id: 5,
            user_id: 7,
            timestamp: i64::MIN,
            vector: vec![1.0, 0.0],
            live: false,
        };
        let restored = CoreStore::restore_iter(2, 17, [Ok::<_, Error>(row.clone())]).unwrap();
        assert_eq!(restored.generation(), 17);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.live_len(), 0);
        assert!(matches!(
            CoreStore::restore_iter(2, 17, [Ok(row), Err(Error::NonFiniteVector)]),
            Err(Error::NonFiniteVector)
        ));
    }

    #[test]
    fn restore_rejects_non_unit_vectors_but_preserves_extreme_normalized_inputs() {
        let mut row = RestoredRecord {
            id: u64::MAX,
            user_id: u64::MAX,
            timestamp: i64::MAX,
            vector: vec![3.0, 4.0],
            live: true,
        };
        assert!(matches!(
            CoreStore::restore(2, 1, vec![row.clone()]),
            Err(Error::NonUnitStoredVector)
        ));
        for vector in [[f32::MAX, f32::MAX], [f32::from_bits(1), 0.0], [3.0, 4.0]] {
            row.vector = normalize_vector(&vector, 2).unwrap();
            let restored = CoreStore::restore(2, 1, vec![row.clone()]).unwrap();
            assert_eq!(restored.record(0).unwrap().vector(), row.vector);
            let hit = restored.search(vector, &Predicate::ALL, 1).unwrap().hits[0];
            assert_eq!(hit.id, u64::MAX);
            assert!(hit.distance.abs() < 1e-6);
        }
    }

    #[test]
    fn exhausted_generation_rejects_mutations_without_partial_changes() {
        let mut store = CoreStore::restore(
            2,
            u64::MAX,
            vec![RestoredRecord {
                id: 1,
                user_id: 7,
                timestamp: 0,
                vector: vec![1.0, 0.0],
                live: true,
            }],
        )
        .unwrap();
        assert_eq!(
            store.add(2, 7, 0, [0.0, 1.0]),
            Err(Error::GenerationExhausted)
        );
        assert_eq!(store.delete(1), Err(Error::GenerationExhausted));
        assert_eq!(store.generation(), u64::MAX);
        assert_eq!(store.len(), 1);
        assert_eq!(store.live_len(), 1);
        assert_eq!(store.filter(&Predicate::ALL), [0]);
    }

    #[test]
    fn mutation_batch_is_ordered_and_atomic() {
        let mut store = CoreStore::new(2).unwrap();
        store.add(1, 7, 10, [1.0, 0.0]).unwrap();
        let generation = store.generation();
        let invalid = [
            Mutation::Add {
                id: 2,
                user_id: 7,
                timestamp: 11,
                vector: &[0.0, 1.0],
            },
            Mutation::Delete(999),
        ];
        assert_eq!(store.apply_batch(&invalid), Err(Error::UnknownId(999)));
        assert_eq!(store.generation(), generation);
        assert_eq!(store.len(), 1);

        let valid = [
            Mutation::Add {
                id: 2,
                user_id: 7,
                timestamp: 11,
                vector: &[0.0, 2.0],
            },
            Mutation::Delete(2),
        ];
        store.apply_batch(&valid).unwrap();
        assert_eq!(store.generation(), generation + 2);
        assert_eq!(store.len(), 2);
        assert_eq!(store.live_len(), 1);
        assert!(!store.record(1).unwrap().is_live());
    }

    #[test]
    fn optimized_exact_matches_fp64_oracle_across_randomized_filters_and_k() {
        fn random_f32(state: &mut u64) -> f32 {
            *state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let unit = (*state >> 40) as f32 / ((1u32 << 24) - 1) as f32;
            unit * 2.0 - 1.0
        }

        for dimension in [1, 2, 3, 7, 8, 15, 16, 31, 64, 384] {
            let mut state = 0x5eed_u64 ^ dimension as u64;
            let mut store = CoreStore::new(dimension).unwrap();
            for row in 0..257u64 {
                let mut vector = (0..dimension)
                    .map(|_| random_f32(&mut state))
                    .collect::<Vec<_>>();
                if vector.iter().all(|value| *value == 0.0) {
                    vector[0] = 1.0;
                }
                store
                    .add(row * 13 + 7, row % 5, row as i64 - 128, vector)
                    .unwrap();
            }
            for row in (0..257u64).step_by(17) {
                store.delete(row * 13 + 7).unwrap();
            }
            let predicates = [
                Predicate::ALL,
                Predicate::new(Some(3), TimestampRange::ALL),
                Predicate::new(None, TimestampRange::new(Some(-50), Some(70))),
                Predicate::new(Some(1), TimestampRange::new(Some(-75), Some(91))),
            ];
            for query_index in 0..8 {
                let mut query = (0..dimension)
                    .map(|_| random_f32(&mut state))
                    .collect::<Vec<_>>();
                if query.iter().all(|value| *value == 0.0) {
                    query[0] = 1.0;
                }
                for predicate in predicates {
                    for k in [1, 3, 10, 32, 64] {
                        let optimized = store.search(&query, &predicate, k).unwrap();
                        let reference = store.search_reference(&query, &predicate, k).unwrap();
                        assert_eq!(
                            optimized, reference,
                            "dimension={dimension} query={query_index} predicate={predicate:?} k={k}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_scan_mode_matches_fp64_oracle_on_near_ties() {
        fn next(state: &mut u64) -> u64 {
            *state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            *state >> 33
        }
        fn unit(state: &mut u64) -> f32 {
            next(state) as f32 / (1u64 << 31) as f32 * 2.0 - 1.0
        }

        for (seed, dimension) in [(1u64, 3usize), (2, 17), (3, 64), (4, 384)] {
            let mut state = seed;
            let bases = (0..8)
                .map(|_| (0..dimension).map(|_| unit(&mut state)).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            let mut store = CoreStore::new(dimension).unwrap();
            // Rows cluster around a few bases: exact duplicates, one-ulp nudges, and a sprinkle
            // of unrelated rows, so FP32 scores land inside the error bound of the cutoff.
            for id in 0..6_000u64 {
                let mut vector = bases[next(&mut state) as usize % bases.len()].clone();
                match next(&mut state) % 4 {
                    0 => {}
                    1 => {
                        let lane = next(&mut state) as usize % dimension;
                        vector[lane] = f32::from_bits(vector[lane].to_bits() ^ 1);
                    }
                    2 => vector
                        .iter_mut()
                        .for_each(|v| *v += unit(&mut state) * 1e-5),
                    _ => vector.iter_mut().for_each(|v| *v = unit(&mut state)),
                }
                store.add(id, id % 3, id as i64, vector).unwrap();
            }
            for id in (0..6_000u64).step_by(7) {
                store.delete(id).unwrap();
            }
            let predicates = [
                Predicate::ALL,
                Predicate::new(Some(1), TimestampRange::ALL),
                Predicate::new(None, TimestampRange::new(Some(100), Some(4_500))),
            ];
            for query_index in 0..6 {
                let mut query = bases[query_index % bases.len()].clone();
                if query_index >= bases.len() / 2 {
                    query.iter_mut().for_each(|v| *v += unit(&mut state) * 1e-6);
                }
                for predicate in predicates {
                    for k in [1, 10, 64] {
                        let reference = store.search_reference(&query, &predicate, k).unwrap();
                        for scan in [
                            ExactScan::Legacy,
                            ExactScan::Certified,
                            ExactScan::Parallel,
                            ExactScan::Int8,
                            ExactScan::Auto,
                        ] {
                            assert_eq!(
                                store.search_with_scan(&query, &predicate, k, scan).unwrap(),
                                reference,
                                "dimension={dimension} query={query_index} {predicate:?} k={k} {scan:?}"
                            );
                        }
                    }
                }
            }

            // A stale plan fails closed with the same row whichever chunk holds the bad pair.
            let query = normalize_vector(&bases[0], dimension).unwrap();
            let mut slots = store.filter(&Predicate::ALL);
            for at in [1, slots.len() / 2, slots.len() - 1] {
                slots.swap(at - 1, at);
                let reference =
                    store.search_normalized_rows_reference(&query, &Predicate::ALL, &slots, 10);
                let parallel = store.search_normalized_rows_with_scan(
                    &query,
                    &Predicate::ALL,
                    &slots,
                    10,
                    ExactScan::Parallel,
                );
                assert!(reference.is_err());
                assert_eq!(parallel, reference, "swapped at {at}");
                slots.swap(at - 1, at);
            }
        }
    }

    #[test]
    fn contiguous_rows_are_aligned_padded_and_mutation_safe() {
        let mut store = CoreStore::new(3).unwrap();
        store.add(9, 1, 0, [1.0, 2.0, 3.0]).unwrap();
        store.add(10, 1, 1, [3.0, 2.0, 1.0]).unwrap();
        assert_eq!(store.padded_row(1).as_ptr() as usize % 32, 0);
        assert_eq!(store.padded_row(1).len(), 8);
        assert!(store.padded_row(1)[3..].iter().all(|value| *value == 0.0));
        assert_eq!(store.record(1).unwrap().vector().len(), 3);
        assert_eq!(store.get(9).unwrap().to_record().vector(), store.row(0));
        let clone = store.clone();
        store.add(11, 1, 2, [0.0, 0.0, 1.0]).unwrap();
        assert_eq!(clone.len(), 2);
        let optimized = store.search([3.0, 2.0, 1.0], &Predicate::ALL, 3).unwrap();
        let reference = store
            .search_reference([3.0, 2.0, 1.0], &Predicate::ALL, 3)
            .unwrap();
        assert_eq!(optimized, reference);
        assert_eq!(optimized.hits[0].id, 10);
    }

    #[test]
    fn sq8_is_bounded_and_preserves_dot_products_for_reranking() {
        let vector = normalize_vector(&[3.0, -4.0, 1.0], 3).unwrap();
        let quantized = Sq8Vector::quantize(&vector).unwrap();
        assert_eq!(quantized.dimension(), 3);
        assert_eq!(quantized.bytes(), 7);
        let exact = vector.iter().map(|value| value * value).sum::<f32>();
        let approximate = quantized.approximate_dot(&vector).unwrap();
        assert!((exact - approximate).abs() < 0.01);
        assert!(matches!(
            quantized.approximate_dot(&[1.0]),
            Err(Error::DimensionMismatch { .. })
        ));
        assert_eq!(Sq8Vector::quantize(&[0.0, 0.0]), Err(Error::ZeroNormVector));
    }
}

#[cfg(test)]
mod filter_timing {
    use super::*;

    /// Local timing probe for timestamp-range materialization (E0/E2 mechanism audit).
    /// `cargo test -p qenlo-core --release filter_timing -- --ignored --nocapture`
    #[test]
    #[ignore = "timing probe, not a correctness test"]
    fn timestamp_range_materialization_timing() {
        let rows = 100_000_u64;
        let mut store = CoreStore::new(384).unwrap();
        let mut vector = vec![0.0_f32; 384];
        // Independent metadata: timestamps are a fixed permutation of slot order.
        for id in 0..rows {
            vector[(id % 384) as usize] = 1.0;
            let timestamp = (id.wrapping_mul(48_271) % rows) as i64 - 50_000;
            store.add(id, id % 97, timestamp, &vector).unwrap();
            vector[(id % 384) as usize] = 0.0;
        }
        for eligible in [
            100_i64, 1_000, 3_000, 6_000, 8_000, 10_000, 12_000, 14_000, 20_000, 30_000, 100_000,
        ] {
            let predicate = Predicate {
                user_id: None,
                timestamp: TimestampRange {
                    lower: None,
                    upper: Some(eligible - 50_000),
                },
            };
            let mut samples = (0..51)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let slots = std::hint::black_box(store.filter(&predicate));
                    assert_eq!(slots.len() as i64, eligible);
                    started.elapsed().as_nanos()
                })
                .collect::<Vec<_>>();
            samples.sort_unstable();
            println!("E={eligible} median_ns={}", samples[25]);
        }
    }
}
