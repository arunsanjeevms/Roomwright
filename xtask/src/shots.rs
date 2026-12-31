//! Draws every window at several scalings and compares it with a picture that somebody
//! has looked at and approved.
//!
//! The approved pictures are small, a quarter of a window's size, and see-through where a
//! window is never the same twice, such as live screens and short messages. The programs
//! that draw say where that is. A window has to look the same at every scaling, so there is
//! only one picture for all of them.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File},
    io::{BufReader, BufWriter},
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    thread,
    time::Instant,
};

use anyhow::{Context, bail, ensure};

use crate::root;

const APPROVED: &str = "shots/approved";
const ACTUAL: &str = "shots/actual";
const DIFFERENT: &str = "shots/diff";
const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
/// So many scalings are drawn at the same time. A busy PC makes the class miss its cues.
const AT_ONCE: usize = 2;
/// An approved picture has one pixel for so many of a window, each way.
const SMALLER: u32 = 4;
/// So many of these pixels are compared together, each way. Letters move a little
/// inside them from one scaling to the next.
const TOGETHER: usize = 2;
/// How far apart two places may be, of 255.
const CLOSE: u8 = 40;
/// How many places of a thousand may look different: a word that ends one letter earlier.
const FEW: usize = 4;

#[derive(clap::Args)]
pub struct Options {
    /// Only scenes and windows with one of these in their names, with commas.
    #[arg(long, default_value = "")]
    only: String,
    /// Draw everything at 100% and keep it as the approved pictures. Look at the changes
    /// before you commit them.
    #[arg(long)]
    approve: bool,
}

/// One program for each part of Roomwright that has windows.
#[derive(Clone, Copy)]
struct Artist {
    package: &'static str,
    example: &'static str,
    /// Whether it can draw some of its windows only.
    can_choose: bool,
    /// How many share its work. What one of them has done can be seen in later windows, so
    /// another number needs new approved pictures.
    parts: usize,
}

const ARTISTS: [Artist; 3] = [
    Artist { package: "roomwright-console", example: "shots", can_choose: true, parts: 3 },
    Artist { package: "roomwright-student", example: "student-shots", can_choose: false, parts: 1 },
    Artist { package: "roomwright-setup", example: "setup-shots", can_choose: false, parts: 1 },
];

pub fn run(options: Options) -> anyhow::Result<()> {
    let (root, began) = (root()?, Instant::now());
    let mut cargo = Process::new(env!("CARGO"));
    cargo.current_dir(root).args(["build", "--locked"]);
    for artist in ARTISTS {
        cargo.args(["-p", artist.package, "--example", artist.example]);
    }
    ensure!(cargo.status()?.success(), "the programs that draw could not be built");
    for folder in [ACTUAL, DIFFERENT] {
        clear(&root.join(folder))?;
    }
    let is_wanted = |name: &str| options.only.split(',').any(|part| name.contains(part));
    if options.approve {
        draw(root, &[("100", 1.0)], &options.only)?;
        let approved = approve(root, options.only.is_empty(), &is_wanted)?;
        println!("{approved} pictures approved after {:.0?}", began.elapsed());
        return Ok(());
    }
    let names = SCALES.map(|scale| format!("{:.0}", scale * 100.0));
    let all: Vec<_> = names.iter().map(String::as_str).zip(SCALES).collect();
    for some in all.chunks(AT_ONCE) {
        draw(root, some, &options.only)?;
    }
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for (name, _) in &all {
        problems.extend(compare(root, name, &is_wanted, &mut seen)?);
    }
    // Without some of the scenes, it isn't known who would have drawn it.
    if options.only.is_empty() {
        for picture in pictures(&root.join(APPROVED))?.into_keys() {
            if !seen.contains(&picture) {
                problems.push(format!("{picture} is approved, but nothing draws it"));
            }
        }
    }
    problems.iter().for_each(|problem| println!("{problem}"));
    let (count, scales) = (seen.len(), SCALES.len());
    println!("{count} windows at {scales} scalings after {:.0?}", began.elapsed());
    ensure!(
        problems.is_empty(),
        "{} look different. {DIFFERENT} shows where. If that is how it should be: \
         cargo xtask shots --approve",
        problems.len()
    );
    Ok(())
}

fn clear(folder: &Path) -> anyhow::Result<()> {
    if folder.exists() {
        fs::remove_dir_all(folder).with_context(|| format!("clearing {}", folder.display()))?;
    }
    Ok(())
}

/// Draws everything into a folder for each of these, all at the same time.
fn draw(root: &Path, all: &[(&str, f32)], only: &str) -> anyhow::Result<()> {
    let one = |artist: Artist, name: &str, scale: f32, part: usize| -> anyhow::Result<()> {
        let folder = root.join(ACTUAL).join(name);
        fs::create_dir_all(&folder)?;
        let program = root.join("target/debug/examples").join(artist.example);
        let mut drawing = Process::new(program);
        let zone = std::env::var_os("TZ").unwrap_or_else(|| "Europe/London".into());
        drawing.current_dir(root).env("TZ", zone).arg(&folder);
        if artist.can_choose {
            drawing.arg(only).arg(scale.to_string()).arg(format!("{part}/{}", artist.parts));
        } else {
            drawing.arg(scale.to_string());
        }
        let ended = drawing.stdout(Stdio::null()).status()?;
        ensure!(ended.success(), "{} failed at {name}", artist.example);
        Ok(())
    };
    let one = &one;
    thread::scope(|scope| {
        let mut drawing = Vec::new();
        for &(name, scale) in all {
            for artist in ARTISTS {
                for part in 1..=artist.parts {
                    drawing.push(scope.spawn(move || one(artist, name, scale, part)));
                }
            }
        }
        drawing.into_iter().try_for_each(|one| match one.join() {
            Ok(done) => done,
            Err(_) => bail!("drawing broke off"),
        })
    })
}

/// The PNG files in a folder, by their names.
fn pictures(folder: &Path) -> anyhow::Result<BTreeMap<String, PathBuf>> {
    let mut found = BTreeMap::new();
    if !folder.exists() {
        return Ok(found);
    }
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension() == Some(OsStr::new("png"))
            && let Some(name) = path.file_stem()
        {
            found.insert(name.to_string_lossy().into_owned(), path);
        }
    }
    Ok(found)
}

/// Keeps what was drawn as the approved pictures. If everything was drawn, approved pictures
/// that nothing draws any more go away.
fn approve(
    root: &Path,
    everything: bool,
    is_wanted: &dyn Fn(&str) -> bool,
) -> anyhow::Result<usize> {
    let folder = root.join(APPROVED);
    fs::create_dir_all(&folder)?;
    let drawn = pictures(&root.join(ACTUAL).join("100"))?;
    for (name, path) in pictures(&folder)? {
        if everything && !drawn.contains_key(&name) {
            fs::remove_file(path)?;
        }
    }
    let mut approved = 0;
    for (name, path) in drawn.iter().filter(|(name, _)| is_wanted(name)) {
        let small = Small::of(path, 1.0, None)?;
        let left = small.dots.iter().filter(|dot| dot[3] > 0).count();
        ensure!(left * 20 > small.dots.len(), "of {name}, almost nothing would be compared");
        small.save(&folder.join(format!("{name}.png")))?;
        approved += 1;
    }
    Ok(approved)
}

/// What is wrong with the pictures of one scaling.
fn compare(
    root: &Path,
    scaling: &str,
    is_wanted: &dyn Fn(&str) -> bool,
    seen: &mut BTreeSet<String>,
) -> anyhow::Result<Vec<String>> {
    let scale = scaling.parse::<f32>()? / 100.0;
    let approved = pictures(&root.join(APPROVED))?;
    let mut problems = Vec::new();
    for (name, path) in pictures(&root.join(ACTUAL).join(scaling))? {
        if !is_wanted(&name) {
            continue;
        }
        let what = format!("{name} at {scaling}%");
        seen.insert(name.clone());
        let Some(approved) = approved.get(&name) else {
            problems.push(format!("{what} is new, and nobody has approved it"));
            continue;
        };
        let approved = Small::load(approved)?;
        let Ok(now) = Small::of(&path, scale, Some((approved.width, approved.height))) else {
            problems.push(format!("{what} has another size"));
            continue;
        };
        let different = approved.different(&now);
        if different.len() * 1000 > FEW * approved.places() {
            let folder = root.join(DIFFERENT).join(scaling);
            fs::create_dir_all(&folder)?;
            now.mark(&different).save(&folder.join(format!("{name}.png")))?;
            problems.push(format!("{what} differs in {} places", different.len()));
        }
    }
    Ok(problems)
}

/// A picture of a window, a quarter as wide and high as the window at 100%.
#[derive(Clone)]
struct Small {
    width: usize,
    height: usize,
    /// Red, green, blue and how much there is of it.
    dots: Vec<[u8; 4]>,
}

impl Small {
    fn load(path: &Path) -> anyhow::Result<Self> {
        let place = || format!("reading {}", path.display());
        let decoder = png::Decoder::new(BufReader::new(File::open(path).with_context(place)?));
        let mut reader = decoder.read_info().with_context(place)?;
        let mut bytes = vec![0; reader.output_buffer_size().with_context(place)?];
        let info = reader.next_frame(&mut bytes).with_context(place)?;
        ensure!(info.color_type == png::ColorType::Rgba, "{} has other colours", path.display());
        let (dots, _) = bytes[..info.buffer_size()].as_chunks::<4>();
        Ok(Self { width: info.width as usize, height: info.height as usize, dots: dots.to_vec() })
    }

    /// Makes a picture of a window smaller. It has to become this large, if that is given.
    fn of(path: &Path, scale: f32, size: Option<(usize, usize)>) -> anyhow::Result<Self> {
        let whole = Self::load(path)?;
        let small = |long: usize| ((long as f32 / scale / SMALLER as f32).round() as usize).max(1);
        let (width, height) = size.unwrap_or((small(whole.width), small(whole.height)));
        // At other scalings, half a pixel may be more or less.
        let fits = |now: usize, wanted: usize| now.abs_diff(wanted) <= 1;
        ensure!(fits(small(whole.width), width) && fits(small(whole.height), height));
        let mut picture = whole.shrink(width, height);
        if let Ok(list) = fs::read_to_string(path.with_extension("txt")) {
            let places = picture.moving(&list)?;
            picture.leave_out(&places);
        }
        Ok(picture)
    }

    /// The places that never look the same twice, from a list of parts of the window. Each
    /// line has `moves` or `still`, then where it is and its size. Later ones lie in front.
    fn moving(&self, list: &str) -> anyhow::Result<BTreeSet<(usize, usize)>> {
        let mut places = BTreeSet::new();
        for line in list.lines() {
            let what = || format!("“{line}” is not a part of a window");
            let (kind, numbers) = line.split_once(' ').with_context(what)?;
            let numbers: Result<Vec<f32>, _> = numbers.split(' ').map(str::parse).collect();
            let Ok([x, y, width, height]) = <[f32; 4]>::try_from(numbers?) else {
                bail!(what());
            };
            let one = (SMALLER as usize * TOGETHER) as f32;
            let range = |from: f32, long: f32, end: usize| {
                ((from / one).floor() as usize)..(((from + long) / one).ceil() as usize).min(end)
            };
            let all = range(y, height, self.rows())
                .flat_map(|row| range(x, width, self.columns()).map(move |column| (column, row)));
            match kind {
                "moves" => places.extend(all),
                "still" => all.for_each(|place| _ = places.remove(&place)),
                _ => bail!(what()),
            }
        }
        Ok(places)
    }

    /// Every dot becomes the average of those it stands for.
    fn shrink(&self, width: usize, height: usize) -> Self {
        let mut dots = Vec::with_capacity(width * height);
        for y in 0..height {
            let rows = y * self.height / height..((y + 1) * self.height).div_ceil(height);
            for x in 0..width {
                let columns = x * self.width / width..((x + 1) * self.width).div_ceil(width);
                let (mut sum, mut count) = ([0_u32; 4], 0);
                for row in rows.clone() {
                    let start = row * self.width;
                    for dot in &self.dots[start + columns.start..start + columns.end] {
                        sum.iter_mut().zip(dot).for_each(|(sum, part)| *sum += u32::from(*part));
                        count += 1;
                    }
                }
                dots.push(sum.map(|sum| (sum / count.max(1)) as u8));
            }
        }
        Self { width, height, dots }
    }

    fn columns(&self) -> usize {
        self.width.div_ceil(TOGETHER)
    }

    fn rows(&self) -> usize {
        self.height.div_ceil(TOGETHER)
    }

    fn places(&self) -> usize {
        self.columns() * self.rows()
    }

    /// The dots that are compared together.
    fn dots_at(&self, (column, row): (usize, usize)) -> impl Iterator<Item = usize> + use<> {
        let (width, left, top) = (self.width, column * TOGETHER, row * TOGETHER);
        let (right, bottom) = ((left + TOGETHER).min(width), (top + TOGETHER).min(self.height));
        (top..bottom).flat_map(move |y| (left..right).map(move |x| y * width + x))
    }

    /// The colour of a place, or nothing if it is left out.
    fn colour(&self, place: (usize, usize)) -> Option<[u8; 3]> {
        let (mut sum, mut count) = ([0_u32; 3], 0);
        for dot in self.dots_at(place).map(|at| self.dots[at]) {
            if dot[3] == 0 {
                return None;
            }
            sum.iter_mut().zip(dot).for_each(|(sum, part)| *sum += u32::from(part));
            count += 1;
        }
        (count > 0).then(|| sum.map(|sum| (sum / count) as u8))
    }

    /// Where two pictures of the same size aren't the same. The border of the window is left
    /// out, because every scaling cuts it off in another place.
    fn different(&self, other: &Self) -> BTreeSet<(usize, usize)> {
        let inside = |end: usize| 1..end.max(1) - 1;
        let all = inside(self.rows())
            .flat_map(|row| inside(self.columns()).map(move |column| (column, row)));
        all.filter(|&place| match (self.colour(place), other.colour(place)) {
            (Some(one), Some(two)) => {
                one.iter().zip(two).any(|(&one, two)| one.abs_diff(two) > CLOSE)
            }
            _ => false,
        })
        .collect()
    }

    /// Makes these places see-through.
    fn leave_out(&mut self, places: &BTreeSet<(usize, usize)>) {
        for at in places.iter().flat_map(|&place| self.dots_at(place)).collect::<Vec<_>>() {
            self.dots[at] = [0; 4];
        }
    }

    /// The same picture, pale, with these places in red.
    fn mark(&self, places: &BTreeSet<(usize, usize)>) -> Self {
        let mut marked = self.clone();
        for dot in &mut marked.dots {
            *dot = [dot[0] / 2 + 127, dot[1] / 2 + 127, dot[2] / 2 + 127, 255];
        }
        for at in places.iter().flat_map(|&place| self.dots_at(place)) {
            marked.dots[at] = [220, 20, 40, 255];
        }
        marked
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        let file = BufWriter::new(File::create(path)?);
        let mut encoder = png::Encoder::new(file, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(self.dots.as_flattened())?;
        Ok(writer.finish()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white window with a dark button in it.
    fn window(scale: f32, button: (usize, usize)) -> Small {
        let long = |logical: usize| (logical as f32 * scale).round() as usize;
        let (width, height) = (long(320), long(160));
        let is_button = |x: usize, y: usize| {
            (long(button.0)..long(button.0 + 80)).contains(&x)
                && (long(button.1)..long(button.1 + 32)).contains(&y)
        };
        let dots = (0..width * height)
            .map(|at| match is_button(at % width, at / width) {
                true => [20, 60, 160, 255],
                false => [250, 250, 250, 255],
            })
            .collect();
        Small { width, height, dots }
    }

    #[test]
    fn a_window_is_the_same_at_every_scaling() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.png");
        let approved = window(1.0, (40, 48)).shrink(80, 40);
        for scale in SCALES {
            window(scale, (40, 48)).save(&path).unwrap();
            let now = Small::of(&path, scale, Some((80, 40))).unwrap();
            assert_eq!(approved.different(&now).len(), 0, "{scale}");
        }
        assert!(Small::of(&path, 1.0, Some((80, 40))).is_err(), "twice as large");
    }

    #[test]
    fn what_has_moved_is_found_unless_it_always_moves() {
        let small = |button| window(1.0, button).shrink(80, 40);
        let (mut approved, now) = (small((40, 48)), small((40, 80)));
        let different = approved.different(&now);
        // 80 by 32 pixels where it was, and as many where it is.
        assert_eq!(different.len(), 2 * 10 * 4);
        assert!(different.len() * 1000 > FEW * approved.places());
        let marked = now.mark(&different);
        assert_eq!(marked.dots.iter().filter(|dot| dot[0] == 220).count(), 2 * 20 * 8);

        // Both are inside something that moves, behind a dialog that has nothing to do with it.
        let list = "moves 36 40 88 80\nstill 200 40 80 80";
        let moving = approved.moving(list).unwrap();
        assert_eq!(moving.len(), 12 * 10);
        approved.leave_out(&moving);
        assert!(approved.different(&now).is_empty());
        // What is somewhere else is still seen.
        assert!(!approved.different(&small((200, 48))).is_empty());
        // So is a dialog in front of it.
        assert!(approved.moving("moves 0 0 320 160\nstill 0 0 320 160").unwrap().is_empty());
        assert!(
            approved.moving("moves 1 2 3").is_err() && approved.moving("runs 1 2 3 4").is_err()
        );
    }

    #[test]
    fn approved_pictures_are_read_as_they_were_written() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.png");
        let mut picture = window(1.0, (0, 0)).shrink(80, 40);
        picture.leave_out(&BTreeSet::from([(39, 19)]));
        picture.save(&path).unwrap();
        assert_eq!(Small::load(&path).unwrap().dots, picture.dots);
        let found = pictures(folder.path()).unwrap();
        assert_eq!(found.keys().collect::<Vec<_>>(), ["window"]);
    }

    #[test]
    fn approving_some_windows_keeps_the_others() {
        let folder = tempfile::tempdir().unwrap();
        let (root, drawn) = (folder.path(), folder.path().join(ACTUAL).join("100"));
        let kept = root.join(APPROVED);
        for folder in [&drawn, &kept] {
            fs::create_dir_all(folder).unwrap();
        }
        window(1.0, (40, 48)).save(&drawn.join("student-panel.png")).unwrap();
        for old in ["student-panel", "lock-student", "room"] {
            fs::write(kept.join(format!("{old}.png")), "old").unwrap();
        }
        let names = || pictures(&kept).unwrap().into_keys().collect::<Vec<_>>();
        assert_eq!(approve(root, false, &|name| name.contains("student")).unwrap(), 1);
        assert_eq!(names(), ["lock-student", "room", "student-panel"]);
        assert!(Small::load(&kept.join("student-panel.png")).is_ok(), "the new one");
        assert_eq!(approve(root, true, &|_| true).unwrap(), 1);
        assert_eq!(names(), ["student-panel"]);
    }
}
