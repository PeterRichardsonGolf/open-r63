use std::path::PathBuf;
use std::process::ExitCode;

pub fn run(dlls: &[PathBuf]) -> Result<ExitCode, Box<dyn std::error::Error>> {
    println!("dll,class,function,index,rva");
    for path in dlls {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("bad DLL path")?;
        for e in rs3_re::extract_natives(name, &std::fs::read(path)?)? {
            let index = e.index.map_or(String::new(), |i| i.to_string());
            println!(
                "{},{},{},{index},0x{:08x}",
                e.dll, e.class, e.function, e.rva
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
