fn main() {
    for file in ["ui.rc", "procdoze.ico", "app.manifest"] {
        println!("cargo:rerun-if-changed={file}");
    }
    embed_resource::compile("ui.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
