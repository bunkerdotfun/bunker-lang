//! The `bunkerc` command.

use bunkerc::{b58, codegen, diag::Diag, idl, ir::Target};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
bunkerc: BunkerLang (.bunker) to a Solana program where every authority is post-quantum

usage:
  bunkerc check FILE.bunker [--target edgenet|mainnet]   parse and check, print warnings
  bunkerc emit  FILE.bunker [options]                    write the Rust crate and idl.json
  bunkerc build FILE.bunker [options]                    emit, then cargo build-sbf: a deployable .so
  bunkerc idl   FILE.bunker [--target ...]               print the IDL

options:
  --target edgenet|mainnet   what `pq signer` means (default edgenet):
                             edgenet  SIMD-0759 ML-DSA-44 typed signer, 33-byte proof in the data
                             mainnet  dev wallet of a Bunker PQ vault (Vector + Falcon/ML-DSA/XMSS)
  --out DIR                  where the crate goes (default target/bunker/<name>-<target>)
  --id ADDRESS               the program's address (else `id \"...\"` in the file, else a keypair)
  --keypair FILE             the program keypair (default <name>-keypair.json next to the file;
                             made with solana-keygen if missing)
  --arch v3|v0               sBPF version for build (default v3)
  --runtime DIR              the bunker-rt crate (default: $BUNKER_RT, else the one beside bunkerc)
";

struct Opts {
    cmd: String,
    file: PathBuf,
    target: Target,
    out: Option<PathBuf>,
    id: Option<String>,
    keypair: Option<PathBuf>,
    arch: String,
    runtime: Option<PathBuf>,
}

fn parse_args() -> Result<Opts, String> {
    let mut a = std::env::args().skip(1);
    let cmd = a.next().ok_or("")?;
    if cmd == "-h" || cmd == "--help" || cmd == "help" {
        return Err(String::new());
    }
    let mut o = Opts {
        cmd,
        file: PathBuf::new(),
        target: Target::Edgenet,
        out: None,
        id: None,
        keypair: None,
        arch: "v3".into(),
        runtime: None,
    };
    let mut file = None;
    while let Some(x) = a.next() {
        let mut val = |name: &str| a.next().ok_or(format!("{name} needs a value"));
        match x.as_str() {
            "--target" => {
                o.target = match val("--target")?.as_str() {
                    "edgenet" => Target::Edgenet,
                    "mainnet" => Target::Mainnet,
                    t => return Err(format!("unknown target `{t}`: edgenet or mainnet")),
                }
            }
            "--out" => o.out = Some(val("--out")?.into()),
            "--id" => o.id = Some(val("--id")?),
            "--keypair" => o.keypair = Some(val("--keypair")?.into()),
            "--arch" => o.arch = val("--arch")?,
            "--runtime" => o.runtime = Some(val("--runtime")?.into()),
            f if !f.starts_with("--") && file.is_none() => file = Some(PathBuf::from(f)),
            f => return Err(format!("unexpected `{f}`")),
        }
    }
    o.file = file.ok_or("which .bunker file?")?;
    Ok(o)
}

/// A Solana tool: in $SOLANA_BIN, on PATH, or in the usual install folders.
fn tool(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(d) = std::env::var("SOLANA_BIN") {
        dirs.push(d.into());
    }
    if let Ok(p) = std::env::var("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    if let Ok(h) = std::env::var("HOME") {
        dirs.push(Path::new(&h).join(".local/share/solana/install/active_release/bin"));
    }
    // Release tarballs unpacked under /opt (e.g. /opt/solana-4.1.2/solana-release/bin), newest first.
    if let Ok(rd) = std::fs::read_dir("/opt") {
        let mut opt: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path().join("solana-release/bin"))
            .filter(|p| p.is_dir())
            .collect();
        opt.sort();
        dirs.extend(opt.into_iter().rev());
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The bunker-rt crate: $BUNKER_RT, else beside the executable (a release archive keeps it in
/// runtime/bunker-rt next to bunkerc), else in the source tree this bunkerc was built from.
fn default_runtime() -> PathBuf {
    if let Ok(r) = std::env::var("BUNKER_RT") {
        return r.into();
    }
    let rel = Path::new("runtime").join("bunker-rt");
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok()).and_then(|e| e.parent().map(Path::to_path_buf)) {
        for base in [dir.clone(), dir.join(".."), dir.join("../..")] {
            if base.join(&rel).join("Cargo.toml").is_file() {
                return base.join(&rel);
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/bunker-rt")
}

/// The public key of a `solana-keygen` keypair file (64 bytes: secret then public).
fn keypair_pubkey(path: &Path) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let bytes: Vec<u8> = v
        .as_array()
        .ok_or("not a keypair file")?
        .iter()
        .map(|x| x.as_u64().map(|b| b as u8))
        .collect::<Option<_>>()
        .ok_or("not a keypair file")?;
    if bytes.len() != 64 {
        return Err(format!("{}: a keypair has 64 bytes", path.display()));
    }
    Ok(bytes[32..].try_into().unwrap())
}

/// The program's address: `--id`, else `id "..."`, else the keypair (made if `create`).
fn program_id(o: &Opts, name: &str, declared: Option<String>, create: bool) -> Result<[u8; 32], String> {
    if let Some(s) = o.id.clone().or(declared) {
        return b58::address(&s).ok_or(format!("`{s}` is not a base58 address"));
    }
    let kp = o.keypair.clone().unwrap_or_else(|| o.file.with_file_name(format!("{name}-keypair.json")));
    if !kp.exists() && !create {
        return Err(format!("no program address yet: pass --id, write `id \"...\"`, or build once to make {}", kp.display()));
    }
    if !kp.exists() {
        let keygen = tool("solana-keygen").ok_or("no program address: pass --id, write `id \"...\"`, or install solana-keygen")?;
        let st = Command::new(keygen)
            .args(["new", "--no-bip39-passphrase", "--silent", "--outfile"])
            .arg(&kp)
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() {
            return Err("solana-keygen failed".into());
        }
        eprintln!("bunkerc: made the program keypair {} (keep it: it is the program's address)", kp.display());
    }
    keypair_pubkey(&kp)
}

fn main() -> ExitCode {
    let o = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("bunkerc: {e}\n");
            }
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&o) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprint!("{e}");
            if !e.ends_with('\n') {
                eprintln!();
            }
            ExitCode::FAILURE
        }
    }
}

fn run(o: &Opts) -> Result<(), String> {
    let file_name = o.file.display().to_string();
    let src = std::fs::read_to_string(&o.file).map_err(|e| format!("bunkerc: {file_name}: {e}"))?;
    let render = |d: &Diag, kind: &str| d.render(kind, &file_name, &src);
    let (name, declared) = bunkerc::header(&src).map_err(|d| render(&d, "error"))?;
    let id = match o.cmd.as_str() {
        "emit" | "build" | "idl" => {
            Some(program_id(o, &name, declared.map(|d| d.0), o.cmd != "idl").map_err(|e| format!("bunkerc: {e}"))?)
        }
        "check" => o.id.as_deref().map(|s| b58::address(s).ok_or(format!("bunkerc: `{s}` is not a base58 address"))).transpose()?,
        c => return Err(format!("bunkerc: unknown command `{c}`\n\n{USAGE}")),
    };
    let checked = bunkerc::compile(&src, o.target, id).map_err(|d| render(&d, "error"))?;
    for w in &checked.warnings {
        eprint!("{}", render(w, "warning"));
    }
    let p = &checked.program;
    let source = o.file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or(file_name.clone());
    match o.cmd.as_str() {
        "check" => {
            let n: usize = p.instructions.len();
            eprintln!("bunkerc: {file_name}: ok for {} ({n} instruction{})", o.target.name(), if n == 1 { "" } else { "s" });
            Ok(())
        }
        "idl" => {
            println!("{}", serde_json::to_string_pretty(&idl::idl(p)).unwrap());
            Ok(())
        }
        _ => {
            let out = o.out.clone().unwrap_or_else(|| PathBuf::from(format!("target/bunker/{}-{}", p.name, o.target.name())));
            let runtime = match &o.runtime {
                Some(r) => r.clone(),
                None => default_runtime(),
            };
            let runtime = runtime.canonicalize().map_err(|e| format!("bunkerc: runtime {}: {e}", runtime.display()))?;
            std::fs::create_dir_all(out.join("src")).map_err(|e| e.to_string())?;
            let write = |rel: &str, text: &str| std::fs::write(out.join(rel), text).map_err(|e| format!("bunkerc: {rel}: {e}"));
            write("Cargo.toml", &codegen::cargo_toml(p, &source, &runtime.display().to_string()))?;
            write("src/lib.rs", &codegen::lib_rs(p, &source))?;
            write("idl.json", &(serde_json::to_string_pretty(&idl::idl(p)).unwrap() + "\n"))?;
            // Start from the runtime's lock file, so builds resolve to the versions it was tested with.
            if !out.join("Cargo.lock").exists() && runtime.join("Cargo.lock").exists() {
                std::fs::copy(runtime.join("Cargo.lock"), out.join("Cargo.lock")).map_err(|e| e.to_string())?;
            }
            eprintln!("bunkerc: wrote {} (src/lib.rs, Cargo.toml, idl.json), program {}", out.display(), b58::encode(&p.id));
            if o.cmd == "emit" {
                return Ok(());
            }
            let sbf = tool("cargo-build-sbf").ok_or("bunkerc: cargo-build-sbf not found: install the Solana CLI or set SOLANA_BIN")?;
            let mut path = std::env::var("PATH").unwrap_or_default();
            if let Ok(h) = std::env::var("HOME") {
                path = format!("{h}/.cargo/bin:{path}");
            }
            let st = Command::new(&sbf)
                .arg("--manifest-path")
                .arg(out.join("Cargo.toml"))
                .arg("--sbf-out-dir")
                .arg(out.join("deploy"))
                .args(["--arch", &o.arch])
                .env("PATH", path)
                .status()
                .map_err(|e| format!("bunkerc: {}: {e}", sbf.display()))?;
            if !st.success() {
                return Err("bunkerc: cargo build-sbf failed (see above)".into());
            }
            let so = out.join("deploy").join(format!("{}.so", p.name));
            let bytes = std::fs::read(&so).map_err(|e| format!("bunkerc: {}: {e}", so.display()))?;
            let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            println!("{} {} bytes sha256 {hash}", so.display(), bytes.len());
            Ok(())
        }
    }
}
