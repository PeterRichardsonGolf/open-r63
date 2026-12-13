use std::path::Path;
use std::process::ExitCode;

use serde_json::{Value, json};
use ue_package::{ObjRef, Package, read_leading_block};

pub struct Options {
    pub names: bool,
    pub imports: bool,
    pub exports: bool,
    pub props: Option<String>,
    pub json: bool,
}

pub fn run(file: &Path, opts: Options) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let pkg = Package::open(file)?;
    let s = &pkg.summary;
    let summary = json!({
        "version": s.version, "licensee": s.licensee, "flags": s.flags,
        "names": s.name_count, "imports": s.import_count, "exports": s.export_count,
        "generations": s.generations.len(), "saved_build": s.saved_build,
    });
    let mut doc = json!({ "summary": summary });
    let mut text = vec![format!(
        "version={} licensee={} names={} imports={} exports={} generations={} saved_build={}",
        s.version,
        s.licensee,
        s.name_count,
        s.import_count,
        s.export_count,
        s.generations.len(),
        s.saved_build.map_or("-".to_owned(), |b| b.to_string())
    )];

    if opts.names {
        let mut rows = Vec::new();
        for (i, n) in pkg.names.iter().enumerate() {
            text.push(format!("{i}\t{}\tflags=0x{:08x}", n.name, n.flags));
            rows.push(json!({ "index": i, "name": n.name, "flags": n.flags }));
        }
        doc["names"] = Value::Array(rows);
    }
    if opts.imports {
        let mut rows = Vec::new();
        for (i, imp) in pkg.imports.iter().enumerate() {
            let class = format!(
                "{}.{}",
                pkg.name(imp.class_package),
                pkg.name(imp.class_name)
            );
            let path = pkg.object_path(ObjRef::Import(i));
            text.push(format!("{i}\t{class}\t{path}"));
            rows.push(json!({ "index": i, "class": class, "path": path }));
        }
        doc["imports"] = Value::Array(rows);
    }
    if opts.exports {
        let mut rows = Vec::new();
        for (i, e) in pkg.exports.iter().enumerate() {
            let class = pkg.class_name(ObjRef::Export(i));
            let path = pkg.object_path(ObjRef::Export(i));
            text.push(format!(
                "{i}\t{class}\t{path}\tflags=0x{:08x}\tsize={}\toffset={}",
                e.flags, e.serial_size, e.serial_offset
            ));
            rows.push(json!({
                "index": i, "class": class, "path": path, "flags": e.flags,
                "size": e.serial_size, "offset": e.serial_offset,
            }));
        }
        doc["exports"] = Value::Array(rows);
    }
    if let Some(name) = &opts.props {
        let i = pkg
            .find_export(name)
            .ok_or_else(|| format!("no export named {name}"))?;
        let block = read_leading_block(&pkg, i)?;
        text.push(format!("props {}:", pkg.object_path(ObjRef::Export(i))));
        if let Some(st) = &block.state {
            text.push(format!(
                "state node={} state={} probe=0x{:016x} latent={} offset={:?}",
                pkg.object_path(st.node),
                pkg.object_path(st.state_node),
                st.probe_mask,
                st.latent_action,
                st.offset
            ));
        }
        let mut rows = Vec::new();
        for t in &block.tags {
            text.push(format!(
                "{} {:?}[{}] {}",
                t.name, t.kind, t.array_index, t.actual_size
            ));
            rows.push(json!({
                "name": t.name, "kind": format!("{:?}", t.kind), "struct": t.struct_name,
                "array_index": t.array_index, "size": t.size, "actual_size": t.actual_size,
                "bool": t.bool_value, "value_offset": t.value_offset,
            }));
        }
        doc["props"] = json!({ "export": i, "tags": rows, "end": block.end });
    }

    if opts.json {
        println!("{}", serde_json::to_string_pretty(&doc)?);
    } else {
        for line in text {
            println!("{line}");
        }
    }
    Ok(ExitCode::SUCCESS)
}
