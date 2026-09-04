fn main() {
    lalrpop::Configuration::new()
        .use_cargo_dir_conventions()
        // Tell Cargo which files matter, instead of re-running on every change.
        .emit_rerun_directives(true)
        .process_file("src/grammar.lalrpop")
        .expect("failed to process LALRPOP grammar");
}
