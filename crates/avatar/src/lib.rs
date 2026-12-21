//! Original Kithrail character catalog v1. Each part is drawn in the same
//! 220-unit coordinate system. No external, model-provided or remote SVG.
use anyhow::{Context, Result, ensure};
use kithrail_core::Avatar;
use std::fmt::Write;

const HAIR: [(&str, &str, &str); 10] = [
    ("#28213e", "#110e22", "#695e99"),
    ("#eae7f4", "#8f91b1", "#ffffff"),
    ("#a74439", "#4d182a", "#ff9866"),
    ("#416bea", "#1a235d", "#75ccff"),
    ("#9770dc", "#452972", "#ecc0ff"),
    ("#eb6d9e", "#732a51", "#ffc8dc"),
    ("#efae5b", "#8e482a", "#fff1ac"),
    ("#319d9f", "#143954", "#9cf4ec"),
    ("#70412e", "#2e1721", "#c57e58"),
    ("#64bc8b", "#164755", "#ceffb2"),
];
const ACCENT: [(&str, &str); 8] = [
    ("#68e4ff", "#3271ba"),
    ("#bca3fc", "#6644af"),
    ("#ffcf70", "#d46947"),
    ("#ff8cbc", "#ab3c83"),
    ("#56e3bc", "#097574"),
    ("#88afff", "#3d5cc0"),
    ("#fc8a79", "#aa3356"),
    ("#bde887", "#568e59"),
];
const SKIN: [(&str, &str, &str); 6] = [
    ("#ffe9db", "#edab99", "#ae5561"),
    ("#ffdec3", "#e39974", "#a65347"),
    ("#edb694", "#c47a63", "#883e4a"),
    ("#d89670", "#995150", "#6d3043"),
    ("#aa6c51", "#713748", "#4c1e38"),
    ("#764639", "#4c2638", "#35172a"),
];

pub fn portrait(a: &Avatar) -> Result<String> {
    ensure!(a.valid(), "unknown character catalog part");
    let (hair, dark, light) = HAIR[a.hair_color as usize];
    let (accent, shade) = ACCENT[a.accent as usize];
    let (iris, depth) = ACCENT[a.eye_color as usize];
    let (skin, shadow, lip) = SKIN[a.skin as usize];
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="220" height="220" viewBox="0 0 220 220">
    <defs>
    <linearGradient id="h" x2="0.28" y2="1"><stop stop-color="{light}"/><stop offset=".28" stop-color="{hair}"/><stop offset=".76" stop-color="{hair}"/><stop offset="1" stop-color="{dark}"/></linearGradient>
    <linearGradient id="i" x2=".12" y2="1"><stop stop-color="#1a172f"/><stop offset=".52" stop-color="{depth}"/><stop offset="1" stop-color="{iris}"/></linearGradient>
    <linearGradient id="j" x2="1" y2=".7"><stop stop-color="{shade}"/><stop offset=".8" stop-color="{accent}"/></linearGradient>
    <radialGradient id="bl"><stop stop-color="#ef777c" stop-opacity=".63"/><stop offset="1" stop-color="#ef777c" stop-opacity="0"/></radialGradient>
    <radialGradient id="b" cx=".39" cy=".32" r=".86"><stop stop-color="{accent}"/><stop offset=".98" stop-color="{shade}"/></radialGradient>
    <radialGradient id="f" cx=".47" cy=".55" r=".62"><stop stop-color="{skin}"/><stop offset=".66" stop-color="{skin}"/><stop offset="1" stop-color="{shadow}"/></radialGradient>
    </defs>
    <rect width="220" height="220" fill="url(#b)"/>
    <path fill="#fff" opacity=".11" d="M0 61L61 0h39L0 100zm0 112L173 0h47v20L20 220H0z"/>
    <path fill="#fff" opacity=".5" d="M33 20l3 9 8 3-8 2-3 10-3-10-8-2 8-3zM196 80l2 6 6 2-6 2-2 6-2-6-6-2 6-2zM23 134l2 6 6 1-6 3-2 5-2-5-6-3 6-1z"/>
    <g stroke-linejoin="round" stroke-linecap="round">
    <g fill="url(#h)" stroke="{dark}" stroke-width="2.7">"##
    );
    out.push_str(match a.hair{
        0=>r#"<path d="M62 159Q37 149 35 117L24 128Q35 104 31 77Q27 39 80 23Q122 3 167 42Q202 70 181 104L193 118L179 114L176 143L160 134L150 172Z"/>"#,
        1=>r#"<circle cx="51" cy="47" r="33"/><circle cx="169" cy="47" r="33"/><path d="M30 57Q25 28 56 24M184 29Q202 53 183 66M57 73Q32 96 39 156L57 147Q93 208 173 149L189 152Q194 98 164 64Z"/>"#,
        2=>r#"<path d="M36 155Q24 80 46 49Q84 0 143 20Q188 36 187 109Q186 148 196 162Q161 182 110 178Q42 177 25 160Z"/>"#,
        3=>r#"<path d="M58 167L46 143L27 146L35 120L17 126L31 97L20 95L33 56L21 50L57 43L43 30L88 24L106 8L134 23L151 15L158 42L198 49L184 66L199 104L186 100L194 138L176 127L165 158L149 145L147 170Z"/>"#,
        4=>r#"<path d="M107 37C166-17 209 28 200 92Q199 143 217 165Q199 160 196 153C192 191 215 199 202 220H121Q156 160 145 119ZM50 130Q10 50 72 30L159 55L174 132L144 156Z"/>"#,
        _=>r#"<path d="M55 155Q12 93 51 41Q90 4 145 28Q208 49 170 145L126 154Z"/>"#,
    });
    if a.hair == 5 {
        for side in ["", "translate(220 0) scale(-1 1)"] {
            write!(
                out,
                r##"<g transform="{side}"><path d="M54 123Q23 128 32 153Q15 167 30 186Q17 193 35 207L22 220H60L51 201Q65 185 51 176Q71 155 54 146L65 129Z"/><path d="M33 151Q49 156 50 173M28 182Q47 181 49 201" fill="none"/><rect x="30" y="195" width="24" height="10" rx="5" fill="{accent}"/></g>"##
            )?;
        }
    }
    write!(
        out,
        r##"</g>
        <path d="M30 224Q33 190 76 184L92 178H129L146 184Q187 190 191 224" stroke="#19172b" stroke-width="3" fill="#29273e"/>
        <path d="M89 153L90 175Q90 184 74 186L110 217L146 186Q128 182 130 174L131 153Z" fill="{skin}" stroke="{lip}" stroke-width="2"/>
        <path d="M89 159L131 157L129 173L100 191L89 178Z" fill="{shadow}"/>"##
    )?;
    out.push_str(match a.outfit{
        0=>r##"<path d="M64 180L78 171L108 212L139 171L159 183L151 198L177 199L189 220H35L45 199H70Z" fill="#262339" stroke="#19172b" stroke-width="2"/><path d="M54 193L93 220M166 193L127 220" stroke="url(#j)" stroke-width="8"/><path d="M79 174L109 215L140 174" fill="none" stroke="white" stroke-width="3"/>"##,
        1=>r##"<path d="M28 224Q28 194 74 183L110 207L146 183Q192 194 194 224Z" fill="#fcfbff" stroke="#312446" stroke-width="2"/><path d="M53 188L77 179L110 204L143 179L167 188L111 219Z" fill="#3c3956"/><path d="M65 188L110 212L155 188" fill="none" stroke="#fafaff" stroke-width="3"/><path d="M108 211L85 204L85 220H135V204Z" fill="url(#j)"/>"##,
        2=>r##"<path d="M22 224Q22 196 52 194Q36 167 82 172L110 204L138 172Q180 169 168 194Q199 198 199 224Z" fill="url(#j)" stroke="#33264d" stroke-width="2.3"/><path d="M52 181Q77 176 110 205Q147 175 162 181L132 216L83 207Z" fill="#1d1c36" opacity=".85"/><path d="M80 199L83 220M140 199L137 220" stroke="white" stroke-width="4"/>"##,
        _=>r##"<path d="M28 222Q36 187 75 184V169L110 190L144 169V184Q190 188 192 222Z" fill="#25233e" stroke="#17182e" stroke-width="3"/><path d="M77 177L109 197L144 177M49 192L38 211M171 192L182 211" fill="none" stroke="url(#j)" stroke-width="6"/><path d="M110 196V220" stroke="#d3d1fa" stroke-width="2"/><path fill="url(#j)" d="M147 194l5 9 9 3-9 4-5 9-4-9-9-4 9-3Z"/>"##,
    });
    for x in [46, 174] {
        write!(
            out,
            r##"<ellipse cx="{x}" cy="118" rx="14" ry="19" fill="{skin}" stroke="{lip}" stroke-width="2"/><ellipse cx="{x}" cy="118" rx="8" ry="11" fill="{shadow}"/>"##
        )?;
    }
    let jaw = match a.face {
        0 => "Q158 158 119 173Q110 177 101 173Q62 158 52 134",
        1 => "Q159 170 110 175Q61 170 52 134",
        _ => "L158 150L119 175Q110 179 101 175L62 150L52 134",
    };
    write!(
        out,
        r##"<path d="M52 134Q24 38 110 34Q196 38 168 134{jaw}Z" fill="url(#f)" stroke="{lip}" stroke-width="2.2"/>
    <path d="M46 112Q61 104 66 82L97 94L93 81L126 95L128 76L158 92L170 118L174 70L110 34L47 59Z" fill="{shadow}" opacity=".5"/>
    <ellipse cx="73" cy="135" rx="19" ry="9" fill="url(#bl)"/><ellipse cx="147" cy="135" rx="19" ry="9" fill="url(#bl)"/>
    <path d="M109 130L107 134L112 135" stroke="{shadow}" fill="none" stroke-width="1.8"/>
    <path d="M59 134l-2 4m8-4l-2 4m8-4l-2 4m80-4l-2 4m8-4l-2 4m8-4l-2 4" stroke="{lip}" opacity=".45"/>"##
    )?;
    let (eye, lash, eyebrow, ry) = match a.eyes {
        0 => (
            "M61 112Q70 91 91 101Q100 111 91 123Q75 133 63 122Z",
            "M60 111Q69 89 94 102",
            "M65 90Q76 83 91 90",
            13,
        ),
        1 => (
            "M60 103Q78 99 96 109Q94 124 76 124Q64 124 60 103Z",
            "M60 102Q78 98 96 109",
            "M63 87L91 95",
            10,
        ),
        2 => (
            "M60 109Q80 90 96 106Q99 121 88 126Q68 131 61 119Z",
            "M60 108Q78 89 95 105",
            "M63 94Q77 82 93 90",
            13,
        ),
        _ => (
            "M60 106Q79 99 96 106Q97 123 80 123Q65 121 60 106Z",
            "M60 106Q79 99 96 106",
            "M64 93Q77 90 90 93",
            10,
        ),
    };
    for side in ["translate(0 0)", "translate(220 0) scale(-1 1)"] {
        write!(
            out,
            r##"<g transform="{side}">
        <path d="{eyebrow}" stroke="{dark}" stroke-width="2.8" fill="none" opacity=".9"/>"##
        )?;
        if a.expression == 2 {
            out.push_str(r##"<path d="M62 115Q78 97 93 114M65 112L58 110" fill="none" stroke="#28182f" stroke-width="4"/>"##);
        } else {
            let side_x = if side == "translate(0 0)" { 76 } else { 144 };
            write!(
                out,
                r##"<defs><clipPath id="eye{side_x}"><path d="{eye}"/></clipPath></defs>
            <path d="{eye}" fill="#fffafb"/>
            <g clip-path="url(#eye{side_x})">
                <ellipse cx="80" cy="112" rx="11.5" ry="{ry}" fill="url(#i)" stroke="#302241" stroke-width="1.6"/>
                <ellipse cx="80" cy="111" rx="5.2" ry="8" fill="#16172d"/>
                <path d="M72 117Q79 126 87 117Q84 125 79 125Q74 125 72 117Z" fill="{iris}"/>
                <path d="M56 105L98 111L98 96L52 93Z" fill="#3b225e" opacity=".24"/>
                <circle cx="76" cy="105" r="4.4" fill="white"/>
                <circle cx="85" cy="117" r="2.3" fill="white"/>
                <path d="M72 112l1 2 2 1-2 1-1 2-1-2-2-1 2-1Z" fill="white"/>
            </g>
            <path d="{lash}" stroke="#25162f" stroke-width="4.6" fill="none"/>
            <path d="M65 106L55 101L61 112L64 116L61 109L57 107Z" fill="#25162f"/>
            <path d="M71 124Q77 127 81 125" stroke="{lip}" stroke-width="1.1" fill="none"/>"##
            )?;
        }
        out.push_str("</g>");
    }
    let mouth = [
        "M100 146Q110 154 120 146",
        "M103 150L117 149",
        "M98 145Q110 150 122 145Q111 169 98 145Z",
        "M102 148Q110 145 118 148",
    ][a.expression as usize];
    write!(
        out,
        r##"<path d="{mouth}" stroke="{lip}" stroke-width="2.1" fill="{}"/><path d="M106 155l6 0" stroke="#fff" opacity=".42" stroke-width="2"/>"##,
        if a.expression == 2 { "#e07183" } else { "none" }
    )?;
    hair_layer(&mut out, a, hair, dark, light)?;
    accessory(&mut out, a.accessory, accent, shade)?;
    out.push_str("</g></svg>");
    Ok(out)
}

fn hair_layer(out: &mut String, a: &Avatar, hair: &str, dark: &str, light: &str) -> Result<()> {
    let (silhouette, strands) = match a.hair {
        0 => (
            "M38 124Q19 65 49 37Q70 17 94 21Q112 4 148 22Q194 40 183 95Q181 126 164 141L163 100Q151 85 148 63Q137 90 84 101L105 74Q76 97 50 100L54 130L41 108Z",
            "M122 29Q82 31 52 77M137 35Q141 68 107 87M154 45Q174 69 169 93M56 98Q92 88 118 47",
        ),
        1 => (
            "M46 161Q23 107 45 57Q55 22 108 20Q158 18 176 61Q194 118 167 160Q173 99 153 78L153 91Q114 90 111 62Q106 80 68 91L73 75Q49 91 52 134Z",
            "M105 29Q119 54 85 80M87 32Q51 58 45 106M123 36Q125 64 145 78M162 52Q181 97 170 115",
        ),
        2 => (
            "M42 169Q14 81 44 45Q79 0 131 18Q193 28 185 105L194 162L158 171Q172 124 157 85L134 91L130 74L127 91L91 91L88 77L82 92L61 89Q47 119 63 172Z",
            "M75 35Q47 71 50 122M100 31Q81 57 86 82M117 28Q108 60 117 82M133 31Q157 67 149 84M161 60Q181 98 173 143",
        ),
        3 => (
            "M31 110L37 74L22 76L51 48L33 36L70 36L61 19L99 24Q110 8 142 9L132 24L164 23L154 32L194 45L176 57L202 87L186 83L184 132L164 113L153 72L140 101L118 62L101 103L100 79L66 94L76 66L46 116L43 99Z",
            "M49 53L87 36L67 65M119 31L105 62L127 49L141 81M144 40L171 61M65 50L49 84",
        ),
        4 => (
            "M32 130Q19 26 98 17Q166 12 178 68Q191 118 172 149L162 130L160 96L142 82L152 89Q126 86 98 46Q99 78 57 95L54 142L46 118Z",
            "M96 28Q59 37 46 91M100 38Q86 74 67 80M117 32Q140 80 163 83M136 30Q172 48 171 99",
        ),
        _ => (
            "M45 149Q15 93 48 41Q61 15 111 18Q168 9 184 71Q193 117 167 151L169 122L154 89L135 72L143 94L111 65L86 95L89 72L61 95L49 121Z",
            "M97 28Q111 54 72 81M65 42Q42 69 43 111M123 33Q116 65 139 79M143 34Q174 60 175 114",
        ),
    };
    write!(
        out,
        r##"<path d="{silhouette}" stroke="{dark}" stroke-width="2.6" fill="url(#h)"/>
        <path d="{strands}" fill="none" stroke="{dark}" stroke-width="1.9" opacity=".43"/>
        <path fill="{light}" opacity=".56" d="M48 64Q63 33 104 30L83 39L84 44L67 49L67 55L60 55ZM133 31L154 38L163 56L153 49L154 55L141 43Z"/>
        <path d="M53 58L58 53M72 41L80 38M155 48L161 57" stroke="#fff" opacity=".5" stroke-width="3.5"/>
        <path d="M95 24Q91 9 75 6Q99 3 106 21" fill="{hair}" stroke="{dark}" stroke-width="2.2"/>"##
    )?;
    Ok(())
}
fn accessory(out: &mut String, id: u8, accent: &str, shade: &str) -> Result<()> {
    match id{
        1=>write!(out,r##"<path d="M33 112Q21 14 110 14Q197 14 187 114" stroke="#25273d" stroke-width="10" fill="none"/><path d="M33 101Q23 13 110 13Q194 10 187 100" stroke="{accent}" stroke-width="3" fill="none"/>
            <rect x="23" y="96" width="24" height="43" rx="12" fill="#2b2843" stroke="#161427" stroke-width="3"/>
            <rect x="173" y="96" width="24" height="43" rx="12" fill="#2b2843" stroke="#161427" stroke-width="3"/>
            <path d="M37 104V130M183 104V130" stroke="{accent}" stroke-width="6"/>
            <path d="M185 132Q177 158 135 154" fill="none" stroke="#302d47" stroke-width="4"/><rect x="128" y="150" width="15" height="9" rx="4" fill="{shade}"/>"##)?,
        2=>out.push_str(r##"<path d="M52 103L39 100M99 111Q110 106 121 111M167 103L182 100" stroke="#1f1930" stroke-width="3.5" fill="none"/><path d="M52 102Q71 96 99 101Q104 130 81 132Q53 137 52 102ZM121 101Q142 97 168 102Q167 135 140 132Q117 129 121 101Z" fill="#86dbff" fill-opacity=".1" stroke="#262039" stroke-width="3.5"/><path d="M60 111L69 103M129 111L137 104" stroke="white" stroke-width="3"/>"##),
        3=>write!(out,r##"<path d="M56 62L65 74L80 70L72 85L80 97L64 91L51 100L53 85L40 77L55 75Z" fill="{accent}" stroke="{shade}" stroke-width="2.6"/><path d="M61 72L63 81L72 83L63 85L60 94L59 85L50 81L59 80Z" fill="#fffbd6"/>"##)?,
        4=>write!(out,r##"<path d="M143 63L170 77M148 76L167 63M156 87L176 94" stroke="#29233e" stroke-width="7"/><path d="M143 63L170 77M148 76L167 63M156 87L176 94" stroke="{accent}" stroke-width="4"/>"##)?,
        5=>write!(out,r##"<path d="M45 132V148M175 132V148" stroke="#ffdd97" stroke-width="3"/><path d="M45 142L54 155L45 168L36 155ZM175 142L184 155L175 168L166 155Z" fill="{accent}" stroke="{shade}" stroke-width="2"/><path d="M40 154L45 148M170 154L175 148" stroke="white" stroke-width="2.5"/>"##)?,
        _=>{}
    }
    Ok(())
}

pub fn png(svg: &str, size: u32) -> Result<Vec<u8>> {
    ensure!((16..=2048).contains(&size), "unsupported render size");
    let scene = resvg::usvg::Tree::from_str(
        svg,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )?;
    let mut pixels =
        resvg::tiny_skia::Pixmap::new(size, size).context("raster allocation failed")?;
    let scale = size as f32 / scene.size().width();
    resvg::render(
        &scene,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Ok(pixels.encode_png()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_part_is_reproducible() -> Result<()> {
        let mut checks = std::collections::BTreeSet::new();
        for i in 0..24u8 {
            let avatar = Avatar {
                version: 1,
                face: i % 3,
                hair: i % 6,
                eyes: i % 4,
                expression: (i / 2) % 4,
                outfit: (i / 3) % 4,
                accessory: (i + 1) % 6,
                skin: i % 6,
                hair_color: i % 10,
                eye_color: i % 8,
                accent: i % 8,
            };
            let xml = portrait(&avatar)?;
            let rendered = png(&xml, 96)?;
            assert!(checks.insert(kithrail_core::digest(&rendered)));
            assert_eq!(rendered, png(&portrait(&avatar)?, 96)?);
        }
        assert!(
            portrait(&Avatar {
                version: 9,
                ..Default::default()
            })
            .is_err()
        );
        Ok(())
    }
}
