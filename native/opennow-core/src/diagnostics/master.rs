use super::{redact_trace, trace_timestamp};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

// The producers rotate their own logs. This guard is above all normal per-file
// rotation limits and bounds reads if a legacy or external writer leaves a huge file.
const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
const ANCHOR_BYTES: usize = 32;
const HEADER: &str = "OpenNOW combined diagnostics · UTC epoch milliseconds\n";

const SOURCES: &[(&str, &str, bool)] = &[
    ("previous.log", "core", true),
    ("current.log", "core", false),
    ("qt-native.log.previous", "qt", true),
    ("qt-native.log", "qt", false),
    ("native-streamer.log.previous", "streamer", true),
    ("native-streamer.previous.log", "streamer", true),
    ("native-streamer.log", "streamer", false),
    ("core-process.log.previous", "process", true),
    ("core-process.log", "process", false),
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
}

impl Stamp {
    fn read(metadata: fs::Metadata) -> io::Result<Self> {
        Ok(Self {
            bytes: metadata.len(),
            modified: metadata.modified()?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct OutputStamp {
    metadata: Stamp,
    tail: [u8; ANCHOR_BYTES],
}

impl OutputStamp {
    fn read(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let metadata = Stamp::read(file.metadata()?)?;
        // A same-size edit can share our last write's timestamp on Linux.
        // Validate the header and the end of the generated log with fixed-size reads.
        let mut header = [0; HEADER.len()];
        file.read_exact(&mut header)?;
        if header != *HEADER.as_bytes() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "master log header changed",
            ));
        }
        let mut tail = [0; ANCHOR_BYTES];
        file.seek(SeekFrom::End(-(ANCHOR_BYTES as i64)))?;
        file.read_exact(&mut tail)?;
        Ok(Self { metadata, tail })
    }
}

#[derive(Clone, Copy, Default)]
struct Cursor {
    stamp: Option<Stamp>,
    offset: u64,
    timestamp: Option<i64>,
    anchor: [u8; ANCHOR_BYTES],
    anchor_len: usize,
}

struct Source {
    file: Option<File>,
    stamp: Option<Stamp>,
    area: &'static str,
    archived: bool,
}

impl Source {
    fn open(path: &Path, area: &'static str, archived: bool) -> io::Result<Self> {
        let (file, stamp) = match File::open(path) {
            Ok(file) => {
                let stamp = Stamp::read(file.metadata()?)?;
                (Some(file), Some(stamp))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (None, None),
            Err(error) => return Err(error),
        };
        Ok(Self {
            file,
            stamp,
            area,
            archived,
        })
    }

    fn can_continue(&mut self, cursor: Cursor) -> io::Result<bool> {
        if self.stamp == cursor.stamp {
            return Ok(true);
        }
        if self.archived
            || !matches!((self.stamp, cursor.stamp), (Some(now), Some(before))
                if now.bytes > before.bytes && now.bytes <= MAX_SOURCE_BYTES)
        {
            return Ok(false);
        }
        if cursor.anchor_len == 0 {
            return Ok(true);
        }
        let file = self.file.as_mut().expect("growing source is open");
        let length = cursor.anchor_len;
        file.seek(SeekFrom::Start(cursor.offset - length as u64))?;
        let mut anchor = [0; ANCHOR_BYTES];
        match file.read_exact(&mut anchor[..length]) {
            Ok(()) => Ok(anchor[..length] == cursor.anchor[..length]),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn read(&mut self, mut cursor: Cursor, traces: &mut Vec<Trace>) -> io::Result<Cursor> {
        if self.stamp == cursor.stamp {
            return Ok(cursor);
        }
        let (Some(file), Some(stamp)) = (&mut self.file, self.stamp) else {
            return Ok(Cursor::default());
        };
        let cutoff = stamp.bytes.saturating_sub(MAX_SOURCE_BYTES);
        let start = cursor.offset.max(cutoff);
        file.seek(SeekFrom::Start(if cutoff > 0 { start - 1 } else { start }))?;
        let mut reader = BufReader::new(file.take(stamp.bytes - start + u64::from(cutoff > 0)));
        if cutoff > 0 {
            cursor.offset = start - 1 + reader.skip_until(b'\n')? as u64;
            traces.push(Trace {
                timestamp: None,
                area: self.area,
                detail: format!("[older entries omitted after reaching the {MAX_SOURCE_BYTES}-byte source limit]"),
            });
        }
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? != 0 {
            if !line.ends_with(b"\n") {
                // Retry from the start of this line when the writer finishes it.
                break;
            }
            cursor.offset += line.len() as u64;
            cursor.anchor_len = line.len().min(ANCHOR_BYTES);
            cursor.anchor[..cursor.anchor_len]
                .copy_from_slice(&line[line.len() - cursor.anchor_len..]);
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            let detail = match text.split_once(' ') {
                Some((prefix, detail)) if let Some(timestamp) = trace_timestamp(prefix) => {
                    cursor.timestamp = Some(timestamp);
                    detail
                }
                _ => text,
            };
            traces.push(Trace {
                timestamp: cursor.timestamp,
                area: self.area,
                detail: redact_trace(detail, usize::MAX),
            });
            line.clear();
        }
        cursor.stamp = Some(stamp);
        Ok(cursor)
    }
}

struct Trace {
    timestamp: Option<i64>,
    area: &'static str,
    detail: String,
}

#[derive(Default)]
pub(super) struct MasterLog {
    cursors: Vec<Cursor>,
    output: Option<OutputStamp>,
    latest_timestamp: Option<i64>,
}

impl MasterLog {
    pub(super) fn refresh(&mut self, directory: &Path) -> io::Result<PathBuf> {
        let path = directory.join("master.log");
        let output = OutputStamp::read(&path).ok();
        let mut sources: Vec<_> = SOURCES
            .iter()
            .map(|(name, area, archived)| Source::open(&directory.join(name), area, *archived))
            .collect::<io::Result<_>>()?;
        let mut append =
            output.is_some() && output == self.output && self.cursors.len() == sources.len();
        if append {
            for (source, cursor) in sources.iter_mut().zip(&self.cursors) {
                if !source.can_continue(*cursor)? {
                    append = false;
                    break;
                }
            }
        }
        let mut traces = Vec::new();
        let mut cursors = Vec::with_capacity(sources.len());
        if append {
            for (source, cursor) in sources.iter_mut().zip(&self.cursors) {
                cursors.push(source.read(*cursor, &mut traces)?);
            }
            // A late trace or wall-clock correction can precede an existing row.
            append = traces
                .iter()
                .all(|trace| trace.timestamp >= self.latest_timestamp);
        }
        if !append {
            traces.clear();
            cursors.clear();
            for source in &mut sources {
                cursors.push(source.read(Cursor::default(), &mut traces)?);
            }
        }

        traces.sort_by_key(|trace| trace.timestamp);
        if !append || !traces.is_empty() {
            let temporary = path.with_extension("log.tmp");
            let mut writer = BufWriter::new(if append {
                OpenOptions::new().append(true).open(&path)?
            } else {
                File::create(&temporary)?
            });
            if !append {
                writer.write_all(HEADER.as_bytes())?;
            }
            for trace in &traces {
                match trace.timestamp {
                    Some(timestamp) => write!(writer, "{timestamp}")?,
                    None => writer.write_all(b"undated")?,
                }
                writeln!(writer, " [{}] {}", trace.area, trace.detail)?;
            }
            writer.flush()?;
            drop(writer);
            if !append {
                fs::rename(&temporary, &path)?;
            }
            self.output = Some(OutputStamp::read(&path)?);
            self.latest_timestamp = traces.last().and_then(|trace| trace.timestamp);
        }
        self.cursors = cursors;
        Ok(path)
    }
}
