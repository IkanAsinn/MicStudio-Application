//! `cargo run -p harness-stub --release`: cetak hasil semua skenario.
fn main() -> std::process::ExitCode {
    let res = harness_stub::run_all();
    let failed = res.iter().filter(|o| !o.passed).count();
    for o in &res {
        println!(
            "[{}] {} ({})",
            if o.passed { "LOLOS" } else { "GAGAL" },
            o.name,
            o.detail
        );
    }
    println!(
        "\n{} skenario, {} gagal (harness tiruan Linux, bukan harness Windows)",
        res.len(),
        failed
    );
    if failed == 0 {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
