use std::io::Write;

use super::*;
use crate::lemma::receipts::Outcome;
use crate::research::library::{About as Work, Cited};
use crate::tex::pdf::pdf_of;

struct Bench {
    papers: Papers,
    state: Arc<State>,
    reach: Reach,
    root: PathBuf,
    dir: tempfile::TempDir,
}

const PAPER: &[&[&str]] = &[
    &["On the tensor product of divisible groups", "We say that a group is divisible if it is."],
    &[],
    &["Theorem 3.7. The tensor product of a torsion", "group with a divisible group van-", "ishes."],
];

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Study");
        fs::create_dir_all(root.join("refs/old")).unwrap();
        fs::write(root.join("main.tex"), "\\documentclass{article}").unwrap();
        fs::write(root.join("main.pdf"), pdf_of("", &[&["An earlier state of the manuscript"]])).unwrap();
        fs::write(root.join("refs/tensor.pdf"), pdf_of("", PAPER)).unwrap();
        fs::write(root.join("refs/old/tensor.pdf"), pdf_of("", &[&["Another paper with the same name"]])).unwrap();
        let state = State::open(&dir.path().join("state")).unwrap();
        let reach = Reach {
            project: state.project_name(&root).unwrap(),
            root: Some(root.clone()),
            main: Some(root.join("main.tex")),
            ..Reach::default()
        };
        Self { papers: Papers::default(), state, reach, root, dir }
    }

    fn ask(&self, tool: &str, asked: Value) -> Answer {
        self.papers.answer(&self.state, &self.reach, tool, &asked, &|| false)
    }

    fn get(&self, tool: &str, asked: Value) -> Value {
        let answer = self.ask(tool, asked);
        assert_eq!(answer.outcome, Outcome::Completed, "{answer:?}");
        answer.result.unwrap()
    }

    fn refused(&self, tool: &str, asked: Value) -> Code {
        self.ask(tool, asked).code.expect("a refusal")
    }

    fn listed(&self) -> Vec<Value> {
        self.get("list_papers", json!({}))["papers"].as_array().unwrap().clone()
    }

    fn document(&self, name: &str) -> String {
        let all = self.listed();
        let one = all.iter().find(|one| one["name"] == name).unwrap_or_else(|| panic!("{name} in {all:?}"));
        one["document"].as_str().unwrap().to_owned()
    }

    fn give(&mut self, name: &str, bytes: &[u8]) -> String {
        let path = self.dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        let document = format!("a-{}", self.reach.given.len());
        let hash = ContentHash::of(bytes);
        self.reach.given.push(Given { document: document.clone(), name: name.into(), path, hash });
        document
    }
}

#[test]
fn a_paper_in_a_folder_that_nobody_opened_is_found_and_read() {
    let bench = Bench::new();
    let all = bench.listed();
    let told: Vec<_> = all.iter().map(|one| (one["name"].as_str().unwrap(), one["role"].as_str().unwrap())).collect();
    assert_eq!(told, [("refs/tensor.pdf", "paper"), ("refs/old/tensor.pdf", "paper"), ("main.pdf", "output")]);
    assert_eq!((&all[0]["pages"], &all[0]["state"]), (&json!(3), &json!("ready")));

    // Over the end of a line, and through a divided word.
    let found = bench.get("search_papers", json!({ "query": "divisible group vanishes" }));
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);
    let one = &found["matches"][0];
    assert_eq!((&one["document"], &one["page"]), (&all[0]["document"], &json!(3)));
    assert!(one["text"].as_str().unwrap().contains("group with a divisible group vanishes."), "{one}");
    assert_eq!(found["searched"], 3);
    // The page that nothing could be read on is told of, and not as one without matches.
    assert_eq!(
        found["unread"],
        json!([{ "document": all[0]["document"], "name": "refs/tensor.pdf", "page": 2, "why": "scan" }])
    );

    let read = bench
        .get("read_pages", json!({ "document": one["document"], "revision": one["revision"], "first": 2, "last": 9 }));
    assert_eq!(read["total"], 3);
    let states: Vec<_> = read["pages"].as_array().unwrap().iter().map(|page| page["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["scan", "text"]);
    assert!(read["pages"][1]["text"].as_str().unwrap().starts_with("Theorem 3.7."));
}

#[test]
fn words_that_are_apart_are_found_when_nothing_else_is() {
    let bench = Bench::new();
    let found = bench.get("search_papers", json!({ "query": "vanishes torsion" }));
    assert_eq!((found["matches"].as_array().unwrap().len(), &found["matches"][0]["page"]), (1, &json!(3)));
    assert_eq!(bench.get("search_papers", json!({ "query": "cohomology" }))["matches"], json!([]));
    assert_eq!(bench.refused("search_papers", json!({ "query": "  " })), Code::Invalid);
}

#[test]
fn a_replaced_file_is_not_taken_for_the_one_that_was_read() {
    let mut bench = Bench::new();
    let document = bench.document("refs/tensor.pdf");
    let read = bench.get("read_pages", json!({ "document": document, "revision": "", "first": 1, "last": 1 }));
    fs::write(bench.root.join("refs/tensor.pdf"), pdf_of("", &[&["A second version"]])).unwrap();
    let again = json!({ "document": document, "revision": read["revision"], "first": 1, "last": 1 });
    assert_eq!(bench.refused("read_pages", again), Code::Outdated);
    let now = bench.get("read_pages", json!({ "document": document, "revision": "", "first": 1, "last": 1 }));
    assert_eq!(now["pages"][0]["text"], "A second version");
    // What was attached counts as it was, whoever asks.
    let given = bench.give("given.pdf", &pdf_of("", &[&["As it was sent"]]));
    bench.get("read_pages", json!({ "document": given, "first": 1, "last": 1 }));
    fs::write(bench.dir.path().join("given.pdf"), pdf_of("", &[&["Something else entirely"]])).unwrap();
    assert_eq!(bench.refused("read_pages", json!({ "document": given, "first": 1, "last": 1 })), Code::Outdated);
}

#[test]
fn what_is_read_by_itself_has_no_neighbours() {
    let mut bench = Bench::new();
    let hidden = bench.document("refs/tensor.pdf");
    bench.reach.root = None;
    let given = bench.give("alone.pdf", &pdf_of("", &[&["Alone"]]));
    fs::write(bench.dir.path().join("beside.pdf"), pdf_of("", &[&["Beside"]])).unwrap();
    let all = bench.listed();
    assert_eq!((all.len(), &all[0]["document"], &all[0]["role"]), (1, &json!(given), &json!("attachment")));
    assert_eq!(bench.refused("read_pages", json!({ "document": hidden, "first": 1, "last": 1 })), Code::NotFound);
    assert_eq!(bench.get("search_papers", json!({ "query": "Beside" }))["matches"], json!([]));
}

#[test]
fn a_linked_paper_elsewhere_needs_a_yes_of_its_own() {
    let mut bench = Bench::new();
    let outside = bench.dir.path().join("library.pdf");
    let bytes = pdf_of("", &[&["Kept in a library"]]);
    fs::write(&outside, &bytes).unwrap();
    let (scope, library) = (Scope::project(&bench.root), bench.state.library().unwrap());
    let (book, work) = (bench.root.join("refs.bib"), Work { title: "Kept".into(), ..Work::default() });
    let link = |key: &str, path: &Path, bytes: &[u8]| {
        let cited = Cited { bibliography: &book, key };
        library.link(&scope, cited, path, ContentHash::of(bytes), &work).unwrap();
    };
    link("kept99", &outside, &bytes);
    let tensor = bench.root.join("refs/tensor.pdf");
    link("tensor07", &tensor, &fs::read(&tensor).unwrap());
    let names = |bench: &Bench| bench.listed().iter().map(|one| one["name"].to_string()).collect::<Vec<_>>();
    assert!(!names(&bench).iter().any(|name| name.contains("library")));
    bench.reach.beyond = true;
    let document = bench.document("library.pdf");
    let all = bench.listed();
    let cited: Vec<_> = all.iter().filter_map(|one| one["cited_as"].as_str()).collect();
    assert_eq!(cited, ["tensor07", "kept99"]);
    bench.get("read_pages", json!({ "document": document, "first": 1, "last": 1 }));
    // To be linked allows these bytes, and not whatever takes their place.
    let kept = fs::read(&outside).unwrap();
    fs::write(&outside, pdf_of("", &[&["A private letter"]])).unwrap();
    assert_eq!(bench.refused("read_pages", json!({ "document": document, "first": 1, "last": 1 })), Code::Outdated);
    assert_eq!(bench.refused("view_page", json!({ "document": document, "page": 1 })), Code::Outdated);
    let found = bench.get("search_papers", json!({ "query": "private letter" }));
    let why: Vec<_> = found["unread"].as_array().unwrap().iter().map(|one| one["why"].as_str().unwrap()).collect();
    assert!(found["matches"] == json!([]) && why.contains(&"replaced"), "{found}");
    assert!(!json!(bench.listed()).to_string().contains("private"));
    fs::write(&outside, kept).unwrap();
    // Taken back, its name opens nothing.
    bench.reach.beyond = false;
    assert_eq!(bench.refused("read_pages", json!({ "document": document, "first": 1, "last": 1 })), Code::NotAllowed);
    // An entry was linked to other bytes than these.
    fs::write(&tensor, pdf_of("", &[&["Another work"]])).unwrap();
    assert!(bench.listed().iter().all(|one| one.get("cited_as").is_none()));
}

#[test]
fn what_cannot_be_read_says_why() {
    let mut bench = Bench::new();
    bench.reach.root = None;
    bench.give("damaged.pdf", b"%PDF-1.7 and then nothing");
    bench.give("scan.pdf", &pdf_of("", &[&[], &[]]));
    bench.give("program.exe", b"MZ\0\0");
    bench.give("old.xlsx", &[0xd0, 0xcf, 0x11, 0xe0, 0, 0]);
    let states: Vec<_> = bench.listed().iter().map(|one| one["state"].as_str().unwrap().to_owned()).collect();
    assert_eq!(states, ["damaged", "ready", "damaged", "encrypted"]);
    let found = bench.get("search_papers", json!({ "query": "word" }));
    let why: Vec<_> = found["unread"].as_array().unwrap().iter().map(|one| one["why"].as_str().unwrap()).collect();
    assert_eq!((why, &found["matches"]), (vec!["damaged", "scan", "damaged", "encrypted"], &json!([])));
}

#[test]
fn the_last_page_of_a_long_paper_is_as_near_as_the_first() {
    let mut bench = Bench::new();
    bench.reach.root = None;
    let lines: Vec<String> = (1..=300).map(|page| format!("This is page {page} of it")).collect();
    let pages: Vec<Vec<&str>> = lines.iter().map(|line| vec![line.as_str()]).collect();
    let pages: Vec<&[&str]> = pages.iter().map(Vec::as_slice).collect();
    // Four pages in front with roman numbers.
    let labels = "/PageLabels << /Nums [0 << /S /r >> 4 << /S /D >>] >>";
    let document = bench.give("long.pdf", &pdf_of(labels, &pages));
    let read = bench.get("read_pages", json!({ "document": document, "first": 300, "last": 300 }));
    assert_eq!(
        read["pages"],
        json!([{ "page": 300, "label": "296", "state": "text", "text": "This is page 300 of it" }])
    );
    let first = bench.get("read_pages", json!({ "document": document, "first": 1, "last": 300 }));
    assert_eq!((first["pages"].as_array().unwrap().len(), &first["pages"][3]["label"]), (MOST_PAGES, &json!("iv")));
    // A word on every page comes in parts that leave none out.
    let (mut seen, mut after) = (Vec::new(), String::new());
    loop {
        let found = bench.get("search_papers", json!({ "query": "this is page", "after": after }));
        seen.extend(found["matches"].as_array().unwrap().iter().map(|one| one["page"].as_u64().unwrap()));
        match found["next"].as_str() {
            Some(next) => after = next.to_owned(),
            None => break,
        }
    }
    assert_eq!(seen, (1..=300).collect::<Vec<_>>());
    assert_eq!(bench.refused("read_pages", json!({ "document": document, "first": 301, "last": 301 })), Code::Invalid);
}

#[test]
fn a_request_that_nobody_wants_any_more_ends() {
    let bench = Bench::new();
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 5
    };
    let answer = bench.papers.answer(&bench.state, &bench.reach, "search_papers", &json!({ "query": "of" }), &stop);
    assert_eq!(answer, Answer::refused(Code::Cancelled));
}

#[test]
fn texts_and_tables_have_pages_that_leave_nothing_out() {
    let mut bench = Bench::new();
    let text: String = (1..=900).map(|line| format!("line number {line}\n")).collect::<String>() + &"ж".repeat(20_000);
    let document = bench.give("notes.py", text.as_bytes());
    let first = bench.get("read_pages", json!({ "document": document, "first": 1, "last": 1 }));
    assert_eq!(first["pages"][0]["label"], "lines 1–200");
    let (total, mut all, mut at) = (first["total"].as_u64().unwrap(), String::new(), 1);
    while at <= total {
        let read = bench.get("read_pages", json!({ "document": document, "first": at, "last": total }));
        for page in read["pages"].as_array().unwrap() {
            all += page["text"].as_str().unwrap();
            at += 1;
        }
    }
    assert!(all == text, "nothing is cut");
    let found = bench.get("search_papers", json!({ "query": "line number 777", "document": document }));
    assert_eq!(found["matches"][0]["label"], "lines 601–800");

    let document = bench.give("values.xlsx", &workbook());
    let read = bench.get("read_pages", json!({ "document": document, "first": 1, "last": 2 }));
    assert_eq!(read["pages"][0]["label"], "Values, rows 1–3");
    assert_eq!(read["pages"][0]["text"], "name\t\tvalue\nAda & B\t\t2.5\nsum\t\t7\n");
}

/// A workbook with words, a gap, a number and a formula with the value it had.
fn workbook() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let sheet = "<worksheet><sheetData>\
        <row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"C1\" t=\"s\"><v>1</v></c></row>\
        <row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>Ada &amp; B</t></is></c><c r=\"C2\"><v>2.5</v></c></row>\
        <row r=\"3\"><c r=\"A3\" t=\"str\"><v>sum</v></c><c r=\"C3\"><f>C2*2</f><v>7</v></c></row>\
        </sheetData></worksheet>";
    for (name, text) in [
        (
            "xl/workbook.xml",
            "<workbook xmlns:r=\"urn:r\"><sheets><sheet name=\"Values\" r:id=\"rId1\"/></sheets></workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"rId1\" Target=\"worksheets/one.xml\"/></Relationships>",
        ),
        ("xl/sharedStrings.xml", "<sst><si><t>name</t></si><si><r><t>va</t></r><r><t>lue</t></r></si></sst>"),
        ("xl/worksheets/one.xml", sheet),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Some programs write no places for the cells of a row.
#[test]
fn cells_without_a_place_follow_each_other() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let sheet = "<worksheet><sheetData>\
        <row><c><v>1</v></c><c><v>2</v></c><c r=\"E1\"><v>5</v></c><c><v>6</v></c></row>\
        <row><c><v>7</v></c><c/><c><v>9</v></c></row>\
        </sheetData></worksheet>";
    for (name, text) in [
        (
            "xl/workbook.xml",
            "<workbook xmlns:r=\"urn:r\"><sheets><sheet name=\"Bare\" r:id=\"a\"/></sheets></workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"a\" Target=\"worksheets/one.xml\"/></Relationships>",
        ),
        ("xl/worksheets/one.xml", sheet),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let sheets = tables(&bytes).unwrap();
    assert_eq!(sheets[0].1, "1,2,,,5,6\n7,,9,,,\n");
}

#[test]
fn words_are_cut_at_any_kind_of_space() {
    for space in ['\u{a0}', '\u{3000}', '\u{2003}', ' '] {
        let text = format!("{0}{1}{2}THEOREM{1}{0}", "é".repeat(50), space, format!("wort{space}").repeat(60));
        let at = text.find("THEOREM").unwrap();
        let shown = around(&text, at);
        assert!(shown.contains("THEOREM") && shown.starts_with("wort"), "{shown}");
    }
}

#[test]
fn a_page_and_a_picture_can_be_looked_at() {
    let mut bench = Bench::new();
    let document = bench.document("refs/tensor.pdf");
    let seen = bench.get("view_page", json!({ "document": document, "page": 2 }));
    assert_eq!((&seen["height"], &seen["image"]["media"]), (&json!(1568), &json!("image/png")));
    let bytes = crate::lemma::kept::decode(seen["image"]["data"].as_str().unwrap()).unwrap();
    assert_eq!(seen["image"]["sha256"], ContentHash::of(&bytes).to_string());
    let part = json!({ "document": document, "page": 2, "left": 20, "top": 50, "right": 60, "bottom": 85 });
    let part = bench.get("view_page", part);
    let bytes = crate::lemma::kept::decode(part["image"]["data"].as_str().unwrap()).unwrap();
    let grey = image::load_from_memory(&bytes).unwrap().to_rgb8();
    assert!(grey.get_pixel(grey.width() / 2, grey.height() / 2).0[0] < 200, "the field is there");

    let mut noise = image::RgbImage::new(3000, 1200);
    let mut seed = 7_u32;
    noise.pixels_mut().for_each(|pixel| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        pixel.0 = [(seed >> 8) as u8, (seed >> 16) as u8, (seed >> 24) as u8];
    });
    let mut bytes = Vec::new();
    noise.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    let photo = bench.give("photo.png", &bytes);
    let seen = bench.get("view_page", json!({ "document": photo, "page": 1 }));
    assert!(seen["image"]["bytes"].as_u64().unwrap() <= 540 * 1024, "{}", seen["image"]["bytes"]);
    for wrong in [json!({ "left": 50, "right": 50 }), json!({ "bottom": 101 }), json!({ "page": 2 })] {
        let mut asked = json!({ "document": photo, "page": 1 });
        asked.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
        assert_eq!(bench.refused("view_page", asked), Code::Invalid);
    }
}

#[test]
fn the_typeset_pages_are_told_from_a_file_of_the_same_name() {
    let bench = Bench::new();
    let folder = bench.state.good_output(&PaperId::of(&bench.root.join("main.tex")));
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("main.pdf"), pdf_of("", &[&["As it was typeset just now"]])).unwrap();
    let built = bench.listed().into_iter().find(|one| one["main"] == true).unwrap();
    assert_eq!((&built["name"], &built["role"]), (&json!("main.tex (typeset pages)"), &json!("output")));
    let read = bench.get("read_pages", json!({ "document": built["document"], "first": 1, "last": 1 }));
    assert_eq!(read["pages"][0]["text"], "As it was typeset just now");
    assert!(bench.listed().iter().any(|one| one["name"] == "main.pdf" && one.get("main").is_none()));
}

#[test]
fn a_quote_is_held_against_its_page() {
    let bench = Bench::new();
    let path = bench.root.join("refs/tensor.pdf");
    assert_eq!(bench.papers.says(&path, 2, "divisible group vanishes"), Some(true));
    assert_eq!(bench.papers.says(&path, 2, "every group vanishes"), Some(false));
    assert_eq!(bench.papers.says(&path, 1, "anything"), None, "a scan says nothing either way");
}

#[test]
fn a_page_of_formulas_says_that_it_can_be_misread() {
    let mut bench = Bench::new();
    let bytes =
        pdf_of("", &[&["a = b + c = d + e", "x = y + z"], &["In words, and with a = b once in a line of text."]]);
    let document = bench.give("formulas.pdf", &bytes);
    let read = bench.get("read_pages", json!({ "document": document, "first": 1, "last": 2 }));
    let states: Vec<&Value> = read["pages"].as_array().unwrap().iter().map(|page| &page["state"]).collect();
    assert_eq!(states, ["uncertain", "text"], "{read}");
}
