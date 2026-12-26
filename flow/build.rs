fn main() {
    println!("cargo:rerun-if-changed=../proto/flowir.proto");
    prost_build::Config::new()
        .compile_protos(&["../proto/flowir.proto"], &["../proto"])
        .expect("compile flow ir proto");
}
