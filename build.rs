fn main() {
    // sem tauri-cli, mudanças em ui/ não refariam o embutido sozinhas
    println!("cargo:rerun-if-changed=ui");
    tauri_build::build()
}
