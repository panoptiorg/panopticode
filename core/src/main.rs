// panopticode — Rust analyst core. Loads CGF, computes bottom-up taint
// summaries (Sharir–Pnueli), composes them across repositories, persists to
// Postgres, emits JSON.
mod proto;
mod trace;
mod ids;
mod catalog;
mod graph;
mod normalize;
mod httplink;
mod ifds;
mod summarystore;
mod compose;
mod heap;
mod impact;
mod report;
mod output;
mod witness;
mod backward;
mod storage;
mod query;
mod cli;
mod phase;
mod shard;
mod scan;

// The allocator of musl is slow with many small blocks and gives no memory back.
#[cfg(target_env = "musl")]
#[global_allocator]
static MEMORY: flow::alloc::FreeLists = flow::alloc::FreeLists;

fn main() -> anyhow::Result<()> {
    cli::run()
}
