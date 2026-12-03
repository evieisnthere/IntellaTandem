//! A small ISO 9660 writer for mastering Tandem discs.
//!
//! Level 2 names (up to 30 characters, upper case, digits, `_` and `.`),
//! nested directories, both path tables. The image is a plain data disc any
//! burning tool can write to a CD-R/RW or DVD±R.

use std::path::{Path, PathBuf};

const SECTOR: usize = 2048;

struct Dir {
    name: String,
    files: Vec<(String, PathBuf, u64)>,
    dirs: Vec<Dir>,
    // assigned during layout
    lba: u32,
    size: u32,
    parent_index: u16,
}

fn iso_name(s: &str) -> String {
    let up: String = s
        .to_ascii_uppercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' { c } else { '_' })
        .collect();
    up.chars().take(30).collect()
}

fn scan(path: &Path, name: String) -> std::io::Result<Dir> {
    let mut d = Dir { name, files: Vec::new(), dirs: Vec::new(), lba: 0, size: 0, parent_index: 1 };
    let mut entries: Vec<_> = std::fs::read_dir(path)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let n = iso_name(&e.file_name().to_string_lossy());
        if p.is_dir() {
            d.dirs.push(scan(&p, n)?);
        } else {
            let len = e.metadata()?.len();
            d.files.push((n, p, len));
        }
    }
    d.files.sort_by(|a, b| a.0.cmp(&b.0));
    d.dirs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(d)
}

fn record(lba: u32, size: u32, flags: u8, name: &[u8]) -> Vec<u8> {
    let nl = name.len();
    let len = 33 + nl + if nl % 2 == 0 { 1 } else { 0 };
    let mut r = vec![0u8; len];
    r[0] = len as u8;
    r[2..6].copy_from_slice(&lba.to_le_bytes());
    r[6..10].copy_from_slice(&lba.to_be_bytes());
    r[10..14].copy_from_slice(&size.to_le_bytes());
    r[14..18].copy_from_slice(&size.to_be_bytes());
    // 2003-11-14 12:00:00 GMT, the Tandem's launch
    r[18..25].copy_from_slice(&[103, 11, 14, 12, 0, 0, 0]);
    r[25] = flags;
    r[28..30].copy_from_slice(&1u16.to_le_bytes());
    r[30..32].copy_from_slice(&1u16.to_be_bytes());
    r[32] = nl as u8;
    r[33..33 + nl].copy_from_slice(name);
    r
}

fn dir_records(d: &Dir, parent: (u32, u32), file_lbas: &[u32]) -> Vec<u8> {
    let mut recs: Vec<Vec<u8>> = vec![record(d.lba, d.size, 2, &[0]), record(parent.0, parent.1, 2, &[1])];
    // ISO 9660 wants entries sorted by name; files and dirs mixed
    let mut items: Vec<(String, Vec<u8>)> = Vec::new();
    for (i, (n, _, len)) in d.files.iter().enumerate() {
        let id = format!("{};1", n);
        items.push((n.clone(), record(file_lbas[i], *len as u32, 0, id.as_bytes())));
    }
    for sd in &d.dirs {
        items.push((sd.name.clone(), record(sd.lba, sd.size, 2, sd.name.as_bytes())));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    recs.extend(items.into_iter().map(|i| i.1));
    let mut out = Vec::new();
    for r in recs {
        // records may not cross a sector boundary
        let room = SECTOR - out.len() % SECTOR;
        if r.len() > room {
            out.resize(out.len() + room, 0);
        }
        out.extend_from_slice(&r);
    }
    out
}

fn dir_bytes(d: &Dir) -> u32 {
    // size of the records, rounded up to sectors
    let fake: Vec<u32> = vec![0; d.files.len()];
    let n = dir_records(d, (0, 0), &fake).len();
    (n.div_ceil(SECTOR) * SECTOR) as u32
}

/// Breadth-first list of directories (path table order).
fn bfs(root: &mut Dir) -> Vec<*mut Dir> {
    let mut order: Vec<*mut Dir> = vec![root as *mut Dir];
    let mut i = 0;
    while i < order.len() {
        let d = unsafe { &mut *order[i] };
        for sd in d.dirs.iter_mut() {
            sd.parent_index = (i + 1) as u16;
            order.push(sd as *mut Dir);
        }
        i += 1;
    }
    order
}

pub fn master(src: &Path, out: &Path, label: &str) -> std::io::Result<u64> {
    let mut root = scan(src, String::new())?;
    let order = bfs(&mut root);
    // layout: 16 system sectors, PVD, terminator, 4 path table sectors...
    let mut lba: u32 = 18;
    let pt_size: usize = order.iter().map(|&d| {
        let n = unsafe { &*d }.name.len().max(1);
        8 + n + n % 2
    }).sum();
    let pt_sectors = pt_size.div_ceil(SECTOR) as u32;
    let pt_l = lba;
    lba += pt_sectors;
    let pt_m = lba;
    lba += pt_sectors;
    for &d in &order {
        let d = unsafe { &mut *d };
        d.size = dir_bytes(d);
        d.lba = lba;
        lba += d.size / SECTOR as u32;
    }
    // files in directory order
    let mut file_lbas: Vec<Vec<u32>> = Vec::new();
    for &d in &order {
        let d = unsafe { &*d };
        let mut v = Vec::new();
        for (_, _, len) in &d.files {
            v.push(lba);
            lba += (*len as usize).div_ceil(SECTOR).max(1) as u32;
        }
        file_lbas.push(v);
    }
    let total = lba;

    let mut img = vec![0u8; total as usize * SECTOR];
    // primary volume descriptor
    let pvd = &mut img[16 * SECTOR..17 * SECTOR];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    let pad = |s: &str, n: usize| -> Vec<u8> {
        let mut v: Vec<u8> = s.bytes().take(n).collect();
        v.resize(n, b' ');
        v
    };
    pvd[8..40].copy_from_slice(&pad("INTELLA TANDEM", 32));
    pvd[40..72].copy_from_slice(&pad(&iso_name(label), 32));
    pvd[80..84].copy_from_slice(&total.to_le_bytes());
    pvd[84..88].copy_from_slice(&total.to_be_bytes());
    pvd[120..122].copy_from_slice(&1u16.to_le_bytes());
    pvd[122..124].copy_from_slice(&1u16.to_be_bytes());
    pvd[124..126].copy_from_slice(&1u16.to_le_bytes());
    pvd[126..128].copy_from_slice(&1u16.to_be_bytes());
    pvd[128..130].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    pvd[130..132].copy_from_slice(&(SECTOR as u16).to_be_bytes());
    pvd[132..136].copy_from_slice(&(pt_size as u32).to_le_bytes());
    pvd[136..140].copy_from_slice(&(pt_size as u32).to_be_bytes());
    pvd[140..144].copy_from_slice(&pt_l.to_le_bytes());
    pvd[148..152].copy_from_slice(&pt_m.to_be_bytes());
    let r = unsafe { &*order[0] };
    let rr = record(r.lba, r.size, 2, &[0]);
    pvd[156..156 + 34].copy_from_slice(&rr[..34]);
    pvd[190..318].copy_from_slice(&pad("", 128));
    pvd[318..446].copy_from_slice(&pad("INTELLA", 128));
    pvd[446..574].copy_from_slice(&pad("", 128));
    pvd[574..702].copy_from_slice(&pad("TANDEM-SDK MASTER", 128));
    for f in [813, 830] {
        pvd[f..f + 16].copy_from_slice(b"2003111412000000");
    }
    for f in [847, 864] {
        pvd[f..f + 16].copy_from_slice(b"0000000000000000");
    }
    pvd[881] = 1;
    // terminator
    let term = &mut img[17 * SECTOR..18 * SECTOR];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
    // path tables
    let mut tl = Vec::new();
    let mut tm = Vec::new();
    for &d in &order {
        let d = unsafe { &*d };
        let name: Vec<u8> = if d.name.is_empty() { vec![0] } else { d.name.as_bytes().to_vec() };
        for (t, be) in [(&mut tl, false), (&mut tm, true)] {
            t.push(name.len() as u8);
            t.push(0);
            t.extend_from_slice(&if be { d.lba.to_be_bytes() } else { d.lba.to_le_bytes() });
            t.extend_from_slice(&if be { d.parent_index.to_be_bytes() } else { d.parent_index.to_le_bytes() });
            t.extend_from_slice(&name);
            if name.len() % 2 == 1 {
                t.push(0);
            }
        }
    }
    img[pt_l as usize * SECTOR..pt_l as usize * SECTOR + tl.len()].copy_from_slice(&tl);
    img[pt_m as usize * SECTOR..pt_m as usize * SECTOR + tm.len()].copy_from_slice(&tm);
    // directories and files
    for (k, &d) in order.iter().enumerate() {
        let d = unsafe { &*d };
        let parent = if k == 0 { (d.lba, d.size) } else {
            let p = unsafe { &*order[d.parent_index as usize - 1] };
            (p.lba, p.size)
        };
        let recs = dir_records(d, parent, &file_lbas[k]);
        let at = d.lba as usize * SECTOR;
        img[at..at + recs.len()].copy_from_slice(&recs);
        for (i, (_, p, len)) in d.files.iter().enumerate() {
            let data = std::fs::read(p)?;
            let at = file_lbas[k][i] as usize * SECTOR;
            img[at..at + *len as usize].copy_from_slice(&data[..*len as usize]);
        }
    }
    std::fs::write(out, &img)?;
    Ok(img.len() as u64)
}
