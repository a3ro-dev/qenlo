<script setup lang="ts">
import { ref } from "vue"
import DitherCanvas from "./components/DitherCanvas.vue"
import Scoreboard from "./components/Scoreboard.vue"
import WinGrid from "./components/WinGrid.vue"
import CodeTabs from "./components/CodeTabs.vue"
import CountUp from "./components/CountUp.vue"
import { scanPoster, stage, waves } from "./paint/art"
import { MEDIAN_LEAD, MIN_LEAD } from "./data/bench"

const GH = "https://github.com/a3ro-dev/qenlo"
const icon = "favicon.svg"

const install = [
  { id: "rust", label: "Rust", code: "cargo add qenlo" },
  { id: "python", label: "Python", code: "pip install qenlo" },
  { id: "ts", label: "TypeScript", code: "npm install @a3ro.dev/qenlo" },
]
const cmd = ref(install[1].id)
const cmdTabs = ref<HTMLButtonElement[]>([])
function pickCmd(id: string) {
  cmd.value = id
  copied.value = false
}
function cmdKey(e: KeyboardEvent, i: number) {
  const n = install.length
  const next = e.key === "ArrowRight" ? (i + 1) % n : e.key === "ArrowLeft" ? (i - 1 + n) % n : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1
  if (next < 0) return
  e.preventDefault()
  pickCmd(install[next].id)
  cmdTabs.value[next]?.focus()
}
const copied = ref(false)
let copiedTimer = 0
async function copyCmd() {
  const id = cmd.value
  try {
    await navigator.clipboard.writeText(install.find((i) => i.id === id)!.code)
    if (cmd.value !== id) return
    copied.value = true
    clearTimeout(copiedTimer)
    copiedTimer = window.setTimeout(() => (copied.value = false), 1400)
  } catch {
    /* ignore */
  }
}

const examples = [
  {
    id: "python",
    label: "Python",
    code: `from qenlo import Collection, Filter, Record

with Collection.memory(dimension=3) as db:
    db.add(Record(id=1, user_id=7, timestamp=10, vector=(1.0, 0.0, 0.0)))
    db.add(Record(id=2, user_id=7, timestamp=20, vector=(0.0, 1.0, 0.0)))

    response = db.search(query=(1.0, 0.0, 0.0), filter=Filter(user_id=7), k=10)
    print(f"Matched ID: {response.results[0].id}")`,
  },
  {
    id: "rust",
    label: "Rust",
    code: `use qenlo::{Collection, CollectionConfig, Filter, NewRecord, TimestampRange};

async fn example() -> Result<(), qenlo::Error> {
    let config = CollectionConfig::cpu_exact(3);
    let collection = Collection::create("./notes.qenlo", config).await?;

    collection.add_batch(&[
        NewRecord { id: 1, user_id: 7, timestamp: 10, vector: vec![1.0, 0.0, 0.0] },
        NewRecord { id: 2, user_id: 7, timestamp: 20, vector: vec![0.0, 1.0, 0.0] },
    ])?;

    let filter = Filter::new(Some(7), TimestampRange::new(Some(0), Some(30)));
    let response = collection.search(&[1.0, 0.0, 0.0], &filter, 10).await?;
    assert_eq!(response.results[0].id, 1);
    collection.close()?;
    Ok(())
}`,
  },
  {
    id: "ts",
    label: "TypeScript",
    code: `import { Collection } from "@a3ro.dev/qenlo";

using db = Collection.memory(3);
db.add({ id: 1n, userId: 7n, timestamp: 10n, vector: [1.0, 0.0, 0.0] });
db.add({ id: 2n, userId: 7n, timestamp: 20n, vector: [0.0, 1.0, 0.0] });

const response = db.search([1.0, 0.0, 0.0], { userId: 7n }, 10);
console.log(\`Matched ID: \${response.results[0]?.id}\`);`,
  },
]

const steps = [
  {
    n: "01",
    title: "Filter first",
    body: "A user index and a timestamp index pick the eligible rows before any vector math. A query for one user reads that user's rows and nothing else.",
  },
  {
    n: "02",
    title: "Screen with int8",
    body: "Every vector is also kept as int8 codes with a per-row scale. The screen runs on AVX-512 VNNI, AVX2, NEON or a portable kernel, whichever the CPU has.",
  },
  {
    n: "03",
    title: "Keep what can still win",
    body: "A certified upper bound on each row's score drops the rows that cannot reach the top 10. No row that could make the list is thrown away.",
  },
  {
    n: "04",
    title: "Rescore in FP64",
    body: "The survivors are scored again from their FP32 vectors in double precision, so the final list matches a brute-force reference exactly.",
  },
]

const engines = ["FAISS", "Qdrant", "Qdrant Edge", "usearch", "LanceDB", "DuckDB", "sqlite-vec", "NumPy"]
</script>

<template>
  <a class="skip" href="#main">Skip to content</a>
  <header class="nav">
    <a class="brand" href="#top" aria-label="Qenlo home">
      <img :src="icon" alt="" width="22" height="22" />
      <span>Qenlo</span>
    </a>
    <nav aria-label="Sections">
      <a href="#benchmarks">Benchmarks</a>
      <a href="#how">How it works</a>
      <a href="#start">Install</a>
      <a href="docs/">Docs</a>
      <a :href="GH">GitHub</a>
    </nav>
    <a class="btn chrome small" href="#start">Get started</a>
  </header>

  <main id="main">
    <section id="top" class="hero">
      <div class="hero-copy">
        <p class="eyebrow">Embedded vector database · Rust, Python, TypeScript</p>
        <h1 class="display">State of the art.<a href="#fine-print" class="star" aria-label="What this claim covers">*</a></h1>
        <p class="lede">
          Qenlo is exact vector search that runs inside your app. In an open benchmark on one x86 server it came first in all
          36 setups against FAISS, Qdrant, usearch, LanceDB, DuckDB, sqlite-vec and NumPy, with filters and without. Every
          answer matched a full-precision reference.
        </p>
        <div class="actions">
          <a class="btn chrome" href="#start">Get started</a>
          <a class="btn ghost" href="#benchmarks">See the numbers</a>
        </div>
        <div class="cmd" role="group" aria-label="Install command">
          <div class="cmd-tabs" role="tablist" aria-label="Language">
            <button
              v-for="(i, n) in install"
              :key="i.id"
              ref="cmdTabs"
              :id="`install-tab-${i.id}`"
              role="tab"
              :aria-selected="cmd === i.id"
              aria-controls="install-panel"
              :tabindex="cmd === i.id ? 0 : -1"
              :class="{ on: cmd === i.id }"
              @click="pickCmd(i.id)"
              @keydown="cmdKey($event, n)"
            >
              {{ i.label }}
            </button>
          </div>
          <div id="install-panel" class="cmd-line" role="tabpanel" :aria-labelledby="`install-tab-${cmd}`">
            <code><span class="prompt">$</span> {{ install.find((i) => i.id === cmd)!.code }}</code>
            <button class="copy" @click="copyCmd">{{ copied ? "Copied" : "Copy" }}</button>
          </div>
        </div>
        <p class="footnote">
          *Exact top-10 search, in process, on one 4-vCPU Intel Xeon with AVX-512. <a href="#fine-print">Read the fine print.</a>
        </p>
      </div>
      <figure class="poster">
        <DitherCanvas
          class="poster-canvas"
          :paint="scanPoster"
          :cell="4"
          :max-cols="200"
          :max-rows="190"
          label="Animation: stored rows are scanned top to bottom, rows that cannot reach the top ten fade, and ten result slots fill in orange."
        />
        <figcaption>One query. Rows that cannot win fade out, the top ten light up.</figcaption>
      </figure>
    </section>

    <section class="stats" aria-label="Benchmark summary">
      <div>
        <strong class="display"><CountUp :to="36" />/36</strong>
        <span>setups won</span>
      </div>
      <div>
        <strong class="display"><CountUp :to="Math.floor(MIN_LEAD * 10) / 10" :decimals="1" suffix="×" /></strong>
        <span>smallest lead over the next engine</span>
      </div>
      <div>
        <strong class="display"><CountUp :to="Math.floor(MEDIAN_LEAD * 10) / 10" :decimals="1" suffix="×" /></strong>
        <span>median lead</span>
      </div>
      <div>
        <strong class="display">1.000</strong>
        <span>recall in every Qenlo run</span>
      </div>
    </section>

    <div class="marquee" aria-label="Engines measured">
      <div class="track">
        <template v-for="k in 2" :key="k">
          <span v-for="e in engines" :key="e + k" :aria-hidden="k === 2 ? 'true' : undefined">{{ e }}</span>
        </template>
      </div>
    </div>

    <section id="benchmarks" class="block">
      <p class="eyebrow">Benchmarks</p>
      <h2 class="display">Every filter, every mode.</h2>
      <p class="intro">
        Two datasets from ann-benchmarks, six filters from none down to one user's last few hundred rows, and three ways of
        running queries. Pick a dataset and a mode. Bars are scaled to Qenlo's faster run in each group.
      </p>
      <Scoreboard />
    </section>

    <section class="block">
      <p class="eyebrow">36 of 36</p>
      <h2 class="display">No setup where it came second.</h2>
      <p class="intro">
        Each square is one setup. The number is how many times faster Qenlo was than the fastest other engine there, taken
        from Qenlo's slower run.
      </p>
      <WinGrid />
    </section>

    <section id="how" class="block">
      <p class="eyebrow">How it works</p>
      <h2 class="display">Four steps per query.</h2>
      <p class="intro">
        Exact search means every eligible row is considered and the top 10 is the true top 10. Qenlo gets there without
        reading every row at full precision.
      </p>
      <div class="steps">
        <article v-for="(s, i) in steps" :key="s.n" class="step">
          <DitherCanvas class="step-art" :paint="stage(i as 0 | 1 | 2 | 3)" :cell="4" :max-cols="90" :max-rows="40" />
          <span class="n">{{ s.n }}</span>
          <h3>{{ s.title }}</h3>
          <p>{{ s.body }}</p>
        </article>
      </div>
    </section>

    <section class="block split">
      <div>
        <p class="eyebrow">No index to build</p>
        <h2 class="display">Ready the moment rows land.</h2>
        <p class="intro">
          Approximate indexes such as HNSW have to be built before the first query, and they return most of the right answers
          instead of all of them. Qenlo keeps one store of IDs, vectors and metadata and searches it directly, so a fresh
          collection answers at once and deletes are visible right away.
        </p>
        <ul class="facts">
          <li><strong>0.64 s</strong> to first query, against 48 to 80 s for Milvus Lite, Chroma and FAISS HNSW.<sup>2</sup></li>
          <li><strong>One file</strong> on disk, reopened with the same results after a restart.</li>
          <li><strong>User and time filters</strong> built in, so tenants and time windows need no extra index.</li>
        </ul>
      </div>
      <CodeTabs :tabs="examples" label="Example code" />
    </section>

    <section class="band">
      <DitherCanvas class="band-art" :paint="waves" :cell="4" :max-cols="260" :max-rows="90" />
      <div class="band-copy">
        <p class="eyebrow">Open research</p>
        <h2 class="display">Every number has a script.</h2>
        <p>
          The benchmark harness, raw results and the research paper are in the repository. Run them on your own machine and
          compare.
        </p>
        <div class="actions">
          <a class="btn chrome" :href="`${GH}/tree/main/benchmarks/exact-filtered`">Benchmark scripts</a>
          <a class="btn ghost" href="QENLO-RESEARCH-PAPER.pdf">Research paper (PDF)</a>
        </div>
      </div>
    </section>

    <section id="start" class="block start">
      <p class="eyebrow">Get started</p>
      <h2 class="display">Install in one line.</h2>
      <div class="start-grid">
        <div v-for="i in install" :key="i.id" class="start-card">
          <h3>{{ i.label }}</h3>
          <code>{{ i.code }}</code>
        </div>
      </div>
      <p class="intro">
        Go, Kotlin and Swift SDKs build from source. Read the <a href="docs/#/quickstart">quickstart</a> or the
        <a href="docs/">full documentation</a>.
      </p>
    </section>

    <section id="fine-print" class="block fine">
      <p class="eyebrow">The fine print</p>
      <h2 class="display">What the asterisk covers.</h2>
      <p class="claim">
        *State of the art here means the fastest exact top-10 vector search, with and without filters, among the engines and
        settings listed below, on the NYTimes (290k × 256) and GloVe (1.18M × 100) datasets, run in process on one 4-vCPU
        Intel Xeon (2.1 GHz, AVX-512 VNNI, 15 GB RAM, no GPU) under Linux. It is not a claim about approximate search, ARM,
        GPUs, ingest speed or memory use.
      </p>

      <div class="fine-grid">
        <div>
          <h3>Where Qenlo is not ahead</h3>
          <ul>
            <li>
              <strong>Loading data.</strong> FAISS loads NYTimes in 0.15 s and GloVe in 0.25 s, though it only copies
              pre-normalized vectors and keeps no metadata. Qenlo takes 0.6 s and 1.4 to 1.6 s from Rust, 1.0 s and 2.5 s from
              Python. DuckDB loads GloVe in 1.0 s. Qenlo loads faster than LanceDB, sqlite-vec, Qdrant Edge and Qdrant.
            </li>
            <li>
              <strong>Memory.</strong> Each row keeps FP32 values plus int8 codes, and the codes are stored twice (one layout
              for single queries, one for batches). That is about 6 bytes per dimension per row, against 4 for a plain FP32
              store.
            </li>
            <li>
              <strong>Python overhead.</strong> Each call through the Python SDK adds about 15 µs. On the smallest filter the
              lead through Python drops to about 1.3× (NYTimes, one user and half their history: 37.6k queries per second
              against usearch's 27.9k).
            </li>
            <li>
              <strong>Approximate search.</strong> Qenlo is exact. When some missed results are fine, an HNSW index answers
              faster: FAISS HNSW took 1.5 ms per query where Qenlo's exact search took 12.9 ms in an earlier test.<sup>2</sup>
            </li>
            <li>
              <strong>Hardware.</strong> Speed was measured on x86 with AVX-512 and with AVX2. ARM64 builds pass their tests
              under emulation, but there is no ARM speed result yet and no GPU result in this benchmark.
            </li>
          </ul>
        </div>
        <div>
          <h3>How it was measured</h3>
          <ul>
            <li>Cosine distance, top 10, 1,000 queries per setup (10,000 for the fast ones).</li>
            <li>
              Every row has a synthetic user id (1,000 users) and a timestamp, so every engine filters the same rows. Filters:
              none, the last 50%, 10% and 1% by time, one user (0.1%), and one user with half their history.
            </li>
            <li>
              Modes: one query at a time on one core; one query at a time with every core allowed; and throughput on 4 cores
              with whatever batching each engine offers. In the all-cores mode the rival is the fastest other engine on any
              number of cores.
            </li>
            <li>
              Recall counts a hit when its true FP64 distance is no larger than the true 10th distance, scored after the clock
              stops. Qenlo scored 1.000 in every setup.
            </li>
            <li>
              The server was shared and timings moved by up to 30%. Qenlo's numbers are the range over two runs, and leads use
              the slower one. Other engines get their best of two earlier runs. A third Qenlo run under the same noise also came
              first in all 36.
            </li>
            <li>
              Qenlo's main numbers come from the Rust API. The other engines were driven from Python, so the Python SDK figures
              are the like-for-like comparison; they are shown where they were measured.
            </li>
          </ul>
          <h3>Engines and settings</h3>
          <ul>
            <li>FAISS 1.16.1 IndexFlatIP, vectors normalized and filter bitmaps built outside the timing.</li>
            <li>usearch 2.26.6 exact search, with eligible rows copied out before timing.</li>
            <li>Qdrant 1.20.3 built from source, over gRPC, exact search with integer payload indexes, batches of 64.</li>
            <li>Qdrant Edge 0.9.0 in process, payload in RAM, HNSW off, 4 segments.</li>
            <li>LanceDB 0.42.1 brute force with prefilter. DuckDB 2.0.1 SQL brute force. sqlite-vec 0.1.9 vec0. NumPy 2.5.5 on one thread.</li>
          </ul>
          <p class="sources">
            Scripts and data:
            <a :href="`${GH}/tree/main/benchmarks/exact-filtered`">benchmarks/exact-filtered</a>,
            <a :href="`${GH}/blob/main/crates/qenlo-core/examples/exact_bench.rs`">exact_bench.rs</a>,
            <a :href="`${GH}/blob/main/benchmarks/exact-filtered/results.jsonl`">results.jsonl</a> and the
            <a :href="`${GH}/blob/main/docs/results-2026-12-12-exact-filtered.md`">full write-up</a>.
          </p>
          <p class="sources">
            <sup>2</sup> From an earlier benchmark on a different machine, recorded in the
            <a :href="`${GH}#readme`">README</a>.
          </p>
        </div>
      </div>
    </section>
  </main>

  <footer class="foot">
    <div class="foot-top">
      <div>
        <a class="brand" href="#top"><img :src="icon" alt="" width="22" height="22" /><span>Qenlo</span></a>
        <p>Exact vector search for apps that keep their data close. Apache-2.0, maintained by a3ro-dev.</p>
      </div>
      <div>
        <h3>Project</h3>
        <a href="docs/">Documentation</a>
        <a href="QENLO-RESEARCH-PAPER.pdf">Research paper</a>
        <a :href="GH">Source on GitHub</a>
        <a :href="`${GH}/issues`">Questions and issues</a>
      </div>
      <div>
        <h3>Policies</h3>
        <a href="privacy.html">Privacy</a>
        <a href="terms.html">Terms</a>
        <a href="cookies.html">Cookies</a>
        <a href="refund.html">Refunds</a>
        <a :href="`${GH}/blob/main/SECURITY.md`">Security</a>
      </div>
    </div>
    <p class="credit">
      Dithered art drawn with the engine from <a href="https://dither-ui.com/">Dither UI</a> by Sasha Fortel (MIT). Type set in
      Michroma and JetBrains Mono. This site stores nothing in your browser and loads nothing from other sites.
    </p>
  </footer>
</template>
