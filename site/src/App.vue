<script setup lang="ts">
import { ref } from "vue"
import DitherCanvas from "./components/DitherCanvas.vue"
import ResultsTable from "./components/ResultsTable.vue"
import CodeTabs from "./components/CodeTabs.vue"
import CountUp from "./components/CountUp.vue"
import { scanPoster, stage, waves } from "./paint/art"
import results from "./data/results.json"

const MIN_LEAD = results.summary.min_lead
const MEDIAN_LEAD = results.summary.median_lead

const GH = "https://github.com/a3ro-dev/qenlo"
const icon = "favicon.svg"

const install = [
  { id: "python", label: "Python", code: "pip install qenlo" },
  { id: "ts", label: "TypeScript", code: "npm install @a3ro.dev/qenlo" },
]
const cmd = ref(install[0].id)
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

const MEMORY = "https://a3ro-dev.github.io/qenlo-memory/"

const systems = [
  ["FAISS 1.16.1", "IndexFlatIP on normalized vectors, filter bitmaps built before timing"],
  ["usearch 2.26.6", "exact search over the eligible rows, copied out before timing"],
  ["Qdrant 1.20.3", "server over gRPC, exact search, integer payload indexes, batches of 64"],
  ["Qdrant Edge 0.9.0", "in process, payload in RAM, HNSW off, 4 segments"],
  ["LanceDB 0.42.1", "brute force with prefilter, default threads"],
  ["DuckDB 2.0.1", "SQL brute force, one thread"],
  ["sqlite-vec 0.1.9", "vec0 table"],
  ["NumPy 2.5.5", "matrix product on one thread"],
]
</script>

<template>
  <a class="skip" href="#main">Skip to content</a>
  <header class="nav">
    <a class="brand" href="#top" aria-label="Qenlo home">
      <img :src="icon" alt="" width="22" height="22" />
      <span>Qenlo</span>
    </a>
    <nav aria-label="Sections">
      <a href="#results">Results</a>
      <a href="#method">Method</a>
      <a href="#install">Install</a>
      <a href="docs/">Docs</a>
      <a :href="GH">GitHub</a>
    </nav>
    <a class="btn chrome small" href="paper/">Read the paper</a>
  </header>

  <main id="main">
    <section id="top" class="hero">
      <div class="hero-copy">
        <p class="eyebrow">Qenlo · embedded vector database</p>
        <h1 class="display">Exact vector search, benchmarked against eight other systems</h1>
        <p class="lede">
          Qenlo is a vector database that runs inside your program. It returns the true nearest neighbours and can limit a
          search to one user or a window of time. We ran it against FAISS, usearch, Qdrant, Qdrant Edge, LanceDB, DuckDB,
          sqlite-vec and NumPy on two public datasets. Across six filters and three ways of running queries, Qenlo was the
          fastest in all 36 setups.
        </p>
        <div class="actions">
          <a class="btn chrome" href="paper/">Read the benchmark paper</a>
          <a class="btn ghost" href="#results">See the results</a>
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
          Measured on one 4-vCPU Intel Xeon with AVX-512, for exact top-10 search. The places where Qenlo is slower are
          <a href="#limits">listed below</a>.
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
        <figcaption>One query. Rows that cannot reach the top ten fade out.</figcaption>
      </figure>
    </section>

    <section class="stats" aria-label="Benchmark summary">
      <div>
        <strong class="display"><CountUp :to="36" />/36</strong>
        <span>setups where Qenlo was fastest</span>
      </div>
      <div>
        <strong class="display"><CountUp :to="Math.round(MIN_LEAD * 10) / 10" :decimals="1" suffix="×" /></strong>
        <span>smallest lead over the next system</span>
      </div>
      <div>
        <strong class="display"><CountUp :to="Math.round(MEDIAN_LEAD * 10) / 10" :decimals="1" suffix="×" /></strong>
        <span>median lead</span>
      </div>
      <div>
        <strong class="display">1.000</strong>
        <span>recall in every Qenlo run</span>
      </div>
    </section>

    <section id="results" class="block">
      <p class="eyebrow">Results</p>
      <h2 class="display">Fastest in every setup we measured</h2>
      <p class="intro">
        A setup is one dataset, one filter and one way of running queries: two datasets, six filters and three modes make 36.
        Qenlo came first in each. The closest any other system got was about half the speed of Qenlo's Rust API.
      </p>
      <figure class="fig">
        <div class="fig-scroll"><picture><source media="(max-width: 620px)" :srcset="'figures/fig1-overview-m.svg'" /><img :src="'figures/fig1-overview.svg'" alt="Bar chart of queries per second with no filter on one core. On NYTimes Qenlo answers about 274 queries a second and the next system, NumPy, 46. On GloVe Qenlo answers 49 and NumPy 20." width="640" /></picture></div>
        <figcaption>
          Figure 1. The plainest setup: no filter, one query at a time on one core. Queries per second on a log scale, higher is
          better. Qenlo's bar is the slower of its two runs.
        </figcaption>
      </figure>

      <h3 class="sub">Every number</h3>
      <p class="intro">Pick a dataset and a mode. Rows go from no filter down to one user inside a 50% time window.</p>
      <ResultsTable />

      <figure class="fig">
        <div class="fig-scroll"><picture><source media="(max-width: 620px)" :srcset="'figures/fig2-lead-heatmap-m.svg'" /><img :src="'figures/fig2-lead-heatmap.svg'" alt="Two grids of six filters by three modes, one per dataset. Each cell gives how many times faster Qenlo was than the fastest other system, from 1.9 to 13.2 times, and names that system." width="760" /></picture></div>
        <figcaption>
          Figure 2. How many times faster Qenlo was than the fastest other system in each setup, with that system named under
          the number. Brighter cells are larger leads.
        </figcaption>
      </figure>
    </section>

    <section class="block">
      <p class="eyebrow">Filters</p>
      <h2 class="display">Tighter filters, bigger gaps</h2>
      <div class="two">
        <div>
          <p class="intro">
            Qenlo reads only the rows a filter lets through, so it speeds up as the filter narrows. On NYTimes it goes from about
            280 queries a second over every row to about 76,000 for one user's 290 rows.
          </p>
          <p class="intro">
            FAISS also gets faster as the filter narrows, but it flattens out near 1,800 queries a second, about half a
            millisecond per query, even when only 152 rows qualify. usearch
            and Qdrant Edge also skip filtered rows, which makes them the closest rivals on the user filters. They still trail by
            three to six times on one core.
          </p>
        </div>
        <div>
          <p class="intro">
            Latency follows the same order. With no filter, Qenlo's median query on NYTimes takes 3.4 ms and its 99th
            percentile 4.4 ms. For one user the median is 12 µs, where Qdrant Edge, the next fastest, takes 41 µs.
          </p>
        </div>
      </div>
      <figure class="fig wide">
        <div class="fig-scroll"><picture><source media="(max-width: 620px)" :srcset="'figures/fig3-selectivity-m.svg'" /><img :src="'figures/fig3-selectivity.svg'" alt="Six line charts of queries per second against the number of rows that pass the filter, for each dataset and mode. Qenlo's line is highest in every panel and rises as the filter narrows." width="980" /></picture></div>
        <figcaption>
          Figure 3. Queries per second against the rows that pass the filter, both on log scales, narrower filters to the right.
          Each panel names its dataset and mode. The dashed line is Qenlo through Python, run in the all-cores mode only.
        </figcaption>
      </figure>
      <figure class="fig">
        <div class="fig-scroll"><picture><source media="(max-width: 620px)" :srcset="'figures/fig4-latency-m.svg'" /><img :src="'figures/fig4-latency.svg'" alt="Median and 99th percentile latency per system on NYTimes, with no filter and with one user. Qenlo has the lowest values in both." width="760" /></picture></div>
        <figcaption>
          Figure 4. Latency of single queries on one core, NYTimes, in milliseconds on a log scale, lower is better. Filled dot
          for the median, open dot for the 99th percentile.
        </figcaption>
      </figure>
    </section>

    <section id="limits" class="block">
      <p class="eyebrow">Limits</p>
      <h2 class="display">Where Qenlo is slower</h2>
      <div class="two">
        <div>
          <p class="intro">
            Loading data is the clearest loss. FAISS loads NYTimes in 0.15 s and Qenlo takes 0.59 s, because Qenlo also builds
            int8 codes and its user and time indexes. On GloVe, DuckDB loads faster too, and LanceDB takes about as long. Qenlo loads faster
            than LanceDB on NYTimes, and many times faster than sqlite-vec and both Qdrant setups.
          </p>
          <ul class="limits">
            <li>Memory: each row keeps FP32 values plus two copies of int8 codes, about 6 bytes per dimension for the vectors alone, where a plain FP32 store needs 4. We worked this out from the storage layout and did not measure it.</li>
            <li>Approximate search: when some missed neighbours are acceptable, an HNSW index answers faster than any exact search, Qenlo's included.</li>
            <li>Hardware: speed was measured on x86 CPUs only. ARM builds pass their tests, but there are no ARM numbers yet.</li>
            <li>GPU: an earlier test of a CUDA prototype, which Qenlo doesn't ship, was 1.29× slower than FAISS's GPU index. That result and this one measure different things. This benchmark is exact search on a CPU with the engine Qenlo ships.</li>
            <li>Python: each call through the Python SDK adds roughly 15 to 20 µs. Through it, Qenlo's smallest lead was 1.35×, measured in the all-cores mode against usearch's one-core result.</li>
          </ul>
        </div>
      </div>
      <figure class="fig">
        <div class="fig-scroll"><picture><source media="(max-width: 620px)" :srcset="'figures/fig5-ingest-m.svg'" /><img :src="'figures/fig5-ingest.svg'" alt="Bar chart of seconds to load each dataset. FAISS is fastest at 0.15 and 0.25 seconds; Qenlo takes 0.59 and 1.56 seconds; the Qdrant setups take 8 to 44 seconds." width="560" /></picture></div>
        <figcaption>Figure 5. Time to load and index each dataset in seconds, lower is better.</figcaption>
      </figure>

      <h3 class="sub">Does the result hold up?</h3>
      <div class="two">
        <div>
          <p class="intro">
            We checked whether the result depends on AVX-512 or on calling Qenlo from Rust. A build that uses only AVX2, which
            nearly every recent x86 CPU has, was fastest in 35 of 36 setups by its slower run. The exception is the 1% time window on
            NYTimes in batched mode, where its two runs reached 0.95× and 1.07× of usearch.
          </p>
          <p class="intro">
            The other systems were called from Python, so the Python SDK is the like-for-like comparison. Through Python, Qenlo was
            fastest in all 12 setups where it was measured, the all-cores mode on both datasets.
          </p>
        </div>
      </div>
      <figure class="fig">
        <div class="fig-scroll"><picture><source media="(max-width: 620px)" :srcset="'figures/fig6-robustness-m.svg'" /><img :src="'figures/fig6-robustness.svg'" alt="Dot plot of Qenlo's lead per setup for the main build, an AVX2-only build and the Python SDK. All dots sit right of the 1× line except one AVX2 setup at 0.95." width="560" /></picture></div>
        <figcaption>Figure 6. Each dot is one setup, placed at Qenlo's speed divided by the fastest other system's. Right of the line means Qenlo was faster.</figcaption>
      </figure>
    </section>

    <section id="method" class="block">
      <p class="eyebrow">Method</p>
      <h2 class="display">How the benchmark was run</h2>
      <dl class="method">
        <div>
          <dt>Datasets</dt>
          <dd>NYTimes (289,761 vectors of 256 dimensions) and GloVe (1,183,514 vectors of 100) from ann-benchmarks. Cosine distance, top 10, 1,000 queries per setup, and 100 for LanceDB, DuckDB and sqlite-vec, which are slower.</dd>
        </div>
        <div>
          <dt>Filters</dt>
          <dd>Every row gets a synthetic user id (its row number mod 1,000) and a timestamp (a seeded random permutation of the row numbers). The six filters are none, time windows holding 50%, 10% and 1% of rows, one user, and one user inside the 50% window.</dd>
        </div>
        <div>
          <dt>Modes</dt>
          <dd>One query at a time on one core. One query at a time on as many cores as each system can use. Throughput on 4 cores with whatever batching each system offers.</dd>
        </div>
        <div>
          <dt>Correctness</dt>
          <dd>A run counts only if it returns the exact top 10. Recall is scored against a float64 brute-force reference after the clock stops. Every counted run, for every system, scored 1.000.</dd>
        </div>
        <div>
          <dt>Machine</dt>
          <dd>One shared 4-vCPU Intel Xeon at 2.1 GHz with AVX-512 VNNI and 15 GB of RAM, no GPU. Timings moved by up to 30%, so Qenlo appears as a range over two runs and every lead uses the slower one. Other systems were measured once each.</dd>
        </div>
        <div>
          <dt>Fairness</dt>
          <dd>Qenlo's main numbers come from its Rust API. The other systems were driven from Python, which is why the Python SDK numbers are reported next to them. Qenlo also ran 20 untimed warm-up queries before each setup, and the other systems ran none.</dd>
        </div>
        <div>
          <dt>Sessions</dt>
          <dd>The other systems were measured in earlier sessions (r4 and r5 in the raw data), and Qenlo's final numbers come from a later one (r7) with newer code. Against the same rival numbers, the older Qenlo build from r4 lost 3 of 36 setups, two of them by under 1%. A single run can come out low on this machine, so some rival figures may understate them.</dd>
        </div>
      </dl>
      <h3 class="sub">Systems and settings</h3>
      <ul class="systems">
        <li v-for="[name, how] in systems" :key="name"><span>{{ name }}</span>{{ how }}</li>
      </ul>

      <h3 class="sub">How Qenlo answers a query</h3>
      <p class="intro">
        Exact search has to consider every eligible row. Qenlo does that without reading every row at full precision.
      </p>
      <div class="steps">
        <article v-for="(s, i) in steps" :key="s.n" class="step">
          <DitherCanvas class="step-art" :paint="stage(i as 0 | 1 | 2 | 3)" :cell="4" :max-cols="90" :max-rows="40" />
          <span class="n">{{ s.n }}</span>
          <h4>{{ s.title }}</h4>
          <p>{{ s.body }}</p>
        </article>
      </div>
    </section>

    <section class="band">
      <DitherCanvas class="band-art" :paint="waves" :cell="4" :max-cols="260" :max-rows="90" />
      <div class="band-copy">
        <p class="eyebrow">Paper</p>
        <h2 class="display">The full write-up</h2>
        <p>
          The paper covers the design, every result, the limits and how to rerun it. The benchmark scripts and the raw results are in the
          repository.
        </p>
        <div class="actions">
          <a class="btn chrome" href="paper/">Read the paper</a>
          <a class="btn ghost" href="QENLO-BENCHMARK-PAPER.pdf">PDF</a>
          <a class="btn ghost" :href="`${GH}/tree/main/benchmarks/exact-filtered`">Scripts and data</a>
        </div>
      </div>
    </section>

    <section id="install" class="block">
      <p class="eyebrow">Install</p>
      <h2 class="display">Use it in your program</h2>
      <p class="intro">Official binaries are free for noncommercial use and private prototypes.
        <a href="mailto:akshatsingh14372@outlook.com">Contact Akshat before commercial use</a>.
        A signed agreement and 40% of each product’s gross revenue are required.
        <a :href="GH + '/blob/main/LICENSE'">Read the license</a>.</p>
      <div class="start-grid">
        <div v-for="i in install" :key="i.id" class="start-card">
          <h3>{{ i.label }}</h3>
          <code>{{ i.code }}</code>
        </div>
      </div>
      <div class="split">
        <div>
          <p class="intro">
            A collection is one file on disk, or lives in memory. Each record has an id, a user id, a timestamp and a vector, and
            a search can filter on the user and the time range.
          </p>
          <p class="intro">
            Go, Kotlin and Swift clients use release binaries. Start with the <a href="docs/#/quickstart">quickstart</a> or read the
            <a href="docs/">documentation</a>.
          </p>
        </div>
        <CodeTabs :tabs="examples" label="Example code" />
      </div>
    </section>

    <section class="block">
      <aside class="related">
        <p class="eyebrow">A separate product</p>
        <h2 class="display">qenlo-memory is built on Qenlo</h2>
        <p>
          Qenlo is the core database. You embed it in your own program and store vectors in it. qenlo-memory is an independent
          product built on top of Qenlo: one local memory that coding agents such as Claude Code, Codex and Cursor share,
          through a command-line tool and an MCP server. It has its own site and its own benchmark paper.
        </p>
        <a class="btn ghost" :href="MEMORY">Visit qenlo-memory</a>
      </aside>
    </section>
  </main>

  <footer class="foot">
    <div class="foot-top">
      <div>
        <a class="brand" href="#top"><img :src="icon" alt="" width="22" height="22" /><span>Qenlo</span></a>
        <p>An embedded vector database for exact search. <a href="https://github.com/a3ro-dev/qenlo/blob/main/LICENSE">Proprietary license</a> · 40% of gross product revenue for commercial use.</p>
      </div>
      <div>
        <h3>Project</h3>
        <a href="docs/">Documentation</a>
        <a href="paper/">Benchmark paper</a>
        <a :href="GH">Source on GitHub</a>
        <a :href="`${GH}/issues`">Questions and issues</a>
        <a :href="MEMORY">qenlo-memory</a>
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
      Michroma, Inter and JetBrains Mono. This site stores nothing in your browser and loads nothing from other sites.
    </p>
  </footer>
</template>
