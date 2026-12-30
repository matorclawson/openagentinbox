use std::{env, fs, path::Path};
fn collect(dir: &Path, items: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("build original web/ first") {
        let p = entry.unwrap().path();
        if p.is_dir() {
            collect(&p, items);
            continue;
        }
        let uri = p.strip_prefix("web/out").unwrap().to_str().unwrap();
        let mime = match p.extension().and_then(|s| s.to_str()).unwrap_or("") {
            "html" => "text/html; charset=utf-8",
            "css" => "text/css",
            "js" | "mjs" => "text/javascript",
            "woff2" => "font/woff2",
            "png" => "image/png",
            "svg" => "image/svg+xml",
            "ico" => "image/x-icon",
            "json" => "application/json",
            _ => "text/plain; charset=utf-8",
        };
        items.push(format!(
            "{:?} => Some(({mime:?},include_bytes!({:?}) as &'static [u8])),",
            format!("/{uri}"),
            p.canonicalize().unwrap()
        ))
    }
}
fn main() {
    println!("cargo:rerun-if-changed=web/out");
    let mut items = vec![];
    collect(Path::new("web/out"), &mut items);
    items.sort();
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("desk.rs"),
        format!(
            "fn asset(p:&str)->Option<(&'static str,&'static [u8])>{{match p{{{} _=>None}}}}",
            items.join("\n")
        ),
    )
    .unwrap();
}
