#[cfg(target_env = "musl")]
#[global_allocator]
static MEMORY: flow::alloc::FreeLists = flow::alloc::FreeLists;

fn main() {
    std::process::exit(flow::cli::run(std::env::args().skip(1).collect()));
}
