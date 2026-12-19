use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub struct ModelFile {
    pub remote_path: &'static str,
    pub local_name: &'static str,
    pub sha256: &'static str,
}

pub struct ModelSpec {
    pub base_url: &'static str,
    pub model: ModelFile,
    pub tokenizer: ModelFile,
}

pub const E5_SMALL_INT8: ModelSpec = ModelSpec {
    base_url: "https://huggingface.co/Xenova/multilingual-e5-small/resolve/761b726dd34fb83930e26aab4e9ac3899aa1fa78",
    model: ModelFile {
        remote_path: "onnx/model_quantized.onnx",
        local_name: "model.onnx",
        sha256: "f80102d3f2a1229f387d3c81909990d8945513e347b0eab049f7de3c6f98c193",
    },
    tokenizer: ModelFile {
        remote_path: "tokenizer.json",
        local_name: "tokenizer.json",
        sha256: "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPaths {
    pub model: PathBuf,
    pub tokenizer: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("model file {name} missing at {path}")]
    Missing { name: &'static str, path: PathBuf },
    #[error("checksum mismatch for {name}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        name: &'static str,
        expected: &'static str,
        actual: String,
    },
    #[error("download of {name} failed")]
    Download {
        name: &'static str,
        #[source]
        source: Box<ureq::Error>,
    },
    #[error("i/o error at {path}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

pub struct ModelManager {
    dir: PathBuf,
    base_url: String,
    spec: &'static ModelSpec,
}

impl ModelManager {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_source(dir, E5_SMALL_INT8.base_url, &E5_SMALL_INT8)
    }

    pub fn with_source(
        dir: impl Into<PathBuf>,
        base_url: impl Into<String>,
        spec: &'static ModelSpec,
    ) -> Self {
        Self {
            dir: dir.into(),
            base_url: base_url.into(),
            spec,
        }
    }

    pub fn fetch(&self) -> Result<ModelPaths, ModelError> {
        fs::create_dir_all(&self.dir).map_err(|source| io_err(&self.dir, source))?;
        Ok(ModelPaths {
            model: self.fetch_file(&self.spec.model)?,
            tokenizer: self.fetch_file(&self.spec.tokenizer)?,
        })
    }

    pub fn verify(&self) -> Result<ModelPaths, ModelError> {
        Ok(ModelPaths {
            model: self.verify_file(&self.spec.model)?,
            tokenizer: self.verify_file(&self.spec.tokenizer)?,
        })
    }

    fn verify_file(&self, file: &ModelFile) -> Result<PathBuf, ModelError> {
        let path = self.dir.join(file.local_name);
        if !path.is_file() {
            return Err(ModelError::Missing {
                name: file.local_name,
                path,
            });
        }
        let actual = hash_file(&path)?;
        if actual != file.sha256 {
            return Err(ModelError::ChecksumMismatch {
                name: file.local_name,
                expected: file.sha256,
                actual,
            });
        }
        Ok(path)
    }

    fn fetch_file(&self, file: &ModelFile) -> Result<PathBuf, ModelError> {
        match self.verify_file(file) {
            Ok(path) => return Ok(path),
            Err(ModelError::Missing { .. } | ModelError::ChecksumMismatch { .. }) => {}
            Err(err) => return Err(err),
        }
        let path = self.dir.join(file.local_name);
        let part = self.dir.join(format!("{}.part", file.local_name));
        let url = format!(
            "{}/{}",
            self.base_url.trim_end_matches('/'),
            file.remote_path
        );
        let actual = download(&url, &part, file.local_name)?;
        if actual != file.sha256 {
            let _ = fs::remove_file(&part);
            return Err(ModelError::ChecksumMismatch {
                name: file.local_name,
                expected: file.sha256,
                actual,
            });
        }
        fs::rename(&part, &path).map_err(|source| io_err(&path, source))?;
        Ok(path)
    }
}

pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn io_err(path: &Path, source: io::Error) -> ModelError {
    ModelError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn hash_file(path: &Path) -> Result<String, ModelError> {
    let mut file = File::open(path).map_err(|source| io_err(path, source))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|source| io_err(path, source))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn download(url: &str, part: &Path, name: &'static str) -> Result<String, ModelError> {
    let response = ureq::get(url)
        .call()
        .map_err(|source| ModelError::Download {
            name,
            source: Box::new(source),
        })?;
    let mut reader = response.into_body().into_reader();
    let result = stream_to_part(&mut reader, part);
    if result.is_err() {
        let _ = fs::remove_file(part);
    }
    result
}

fn stream_to_part(reader: &mut impl Read, part: &Path) -> Result<String, ModelError> {
    let mut out = File::create(part).map_err(|source| io_err(part, source))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|source| io_err(part, source))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|source| io_err(part, source))?;
    }
    out.sync_all().map_err(|source| io_err(part, source))?;
    Ok(hex(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    const MODEL_BYTES: &[u8] = b"invented model bytes";
    const TOKENIZER_BYTES: &[u8] = b"{\"invented\":\"tokenizer\"}";

    fn sha(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn spec(model_sha: &'static str, tokenizer_sha: &'static str) -> &'static ModelSpec {
        Box::leak(Box::new(ModelSpec {
            base_url: "",
            model: ModelFile {
                remote_path: "onnx/m.onnx",
                local_name: "model.onnx",
                sha256: model_sha,
            },
            tokenizer: ModelFile {
                remote_path: "tok.json",
                local_name: "tokenizer.json",
                sha256: tokenizer_sha,
            },
        }))
    }

    fn good_spec() -> &'static ModelSpec {
        spec(leak(sha(MODEL_BYTES)), leak(sha(TOKENIZER_BYTES)))
    }

    fn serve() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                counter.fetch_add(1, Ordering::SeqCst);
                let mut line = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                reader.read_line(&mut line).unwrap();
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                }
                let body = if line.contains("tok.json") {
                    TOKENIZER_BYTES
                } else {
                    MODEL_BYTES
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        (url, hits)
    }

    fn write_files(dir: &Path, model: &[u8], tokenizer: &[u8]) {
        fs::write(dir.join("model.onnx"), model).unwrap();
        fs::write(dir.join("tokenizer.json"), tokenizer).unwrap();
    }

    #[test]
    fn verify_accepts_matching_hashes() {
        let dir = tempfile::tempdir().unwrap();
        write_files(dir.path(), MODEL_BYTES, TOKENIZER_BYTES);
        let paths = ModelManager::with_source(dir.path(), "", good_spec())
            .verify()
            .unwrap();
        assert_eq!(paths.model, dir.path().join("model.onnx"));
        assert_eq!(paths.tokenizer, dir.path().join("tokenizer.json"));
    }

    #[test]
    fn verify_mismatch_leaves_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        write_files(dir.path(), b"user supplied bytes", TOKENIZER_BYTES);
        let err = ModelManager::with_source(dir.path(), "", good_spec())
            .verify()
            .unwrap_err();
        assert!(matches!(
            err,
            ModelError::ChecksumMismatch {
                name: "model.onnx",
                ..
            }
        ));
        assert_eq!(
            fs::read(dir.path().join("model.onnx")).unwrap(),
            b"user supplied bytes"
        );
    }

    #[test]
    fn verify_reports_missing() {
        let dir = tempfile::tempdir().unwrap();
        let err = ModelManager::with_source(dir.path(), "", good_spec())
            .verify()
            .unwrap_err();
        assert!(matches!(
            err,
            ModelError::Missing {
                name: "model.onnx",
                ..
            }
        ));
    }

    #[test]
    fn fetch_downloads_verifies_and_renames() {
        let dir = tempfile::tempdir().unwrap();
        let (url, hits) = serve();
        let manager = ModelManager::with_source(dir.path().join("nested"), url, good_spec());
        let paths = manager.fetch().unwrap();
        assert_eq!(fs::read(&paths.model).unwrap(), MODEL_BYTES);
        assert_eq!(fs::read(&paths.tokenizer).unwrap(), TOKENIZER_BYTES);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert!(!dir.path().join("nested/model.onnx.part").exists());
        manager.verify().unwrap();
    }

    #[test]
    fn fetch_wrong_hash_leaves_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let (url, _) = serve();
        let bad = spec(leak(sha(b"something else")), leak(sha(TOKENIZER_BYTES)));
        let err = ModelManager::with_source(dir.path(), url, bad)
            .fetch()
            .unwrap_err();
        assert!(matches!(
            err,
            ModelError::ChecksumMismatch {
                name: "model.onnx",
                ..
            }
        ));
        assert!(!dir.path().join("model.onnx").exists());
        assert!(!dir.path().join("model.onnx.part").exists());
    }

    #[test]
    fn fetch_skips_existing_valid_files() {
        let dir = tempfile::tempdir().unwrap();
        write_files(dir.path(), MODEL_BYTES, TOKENIZER_BYTES);
        let (url, hits) = serve();
        ModelManager::with_source(dir.path(), url, good_spec())
            .fetch()
            .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
}
