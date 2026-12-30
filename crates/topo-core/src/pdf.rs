//! Minimal single-page PDF 1.4 writer wrapping a JPEG byte stream (zero external deps).
//!
//! Exact port of `buildPdfBytes` in `src/lib/export.ts`.

/// Build a valid single-page PDF document embedding `jpeg_bytes` as a `/DCTDecode` XObject.
pub fn build_pdf_bytes(
    jpeg_bytes: &[u8],
    img_w: u32,
    img_h: u32,
    page_w: f32,
    page_h: f32,
) -> Vec<u8> {
    let pw = (page_w * 0.75).ceil().max(100.0) as u32;
    let ph = (page_h * 0.75).ceil().max(100.0) as u32;

    let mut out = Vec::with_capacity(jpeg_bytes.len() + 1024);
    let mut offsets = [0usize; 6];

    out.extend_from_slice(b"%PDF-1.4\n");

    let push_obj = |out: &mut Vec<u8>, offsets: &mut [usize; 6], id: usize, body: &[u8]| {
        offsets[id] = out.len();
        out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };

    push_obj(
        &mut out,
        &mut offsets,
        1,
        b"<< /Type /Catalog /Pages 2 0 R >>",
    );
    push_obj(
        &mut out,
        &mut offsets,
        2,
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    );
    let page_dict = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
    );
    push_obj(&mut out, &mut offsets, 3, page_dict.as_bytes());

    let img_head = format!(
        "<< /Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        jpeg_bytes.len()
    );
    let mut obj4 = Vec::with_capacity(img_head.len() + jpeg_bytes.len() + 10);
    obj4.extend_from_slice(img_head.as_bytes());
    obj4.extend_from_slice(jpeg_bytes);
    obj4.extend_from_slice(b"\nendstream");
    push_obj(&mut out, &mut offsets, 4, &obj4);

    let content = format!("q {pw} 0 0 {ph} 0 0 cm /Im0 Do Q");
    let obj5 = format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    );
    push_obj(&mut out, &mut offsets, 5, obj5.as_bytes());

    let xref_pos = out.len();
    out.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for &off in &offsets[1..=5] {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF").as_bytes(),
    );

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_pdf_with_accurate_xref() {
        let fake_jpeg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0xFF, 0xD9];
        let pdf = build_pdf_bytes(&fake_jpeg, 1200, 600, 800.0, 400.0);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.contains("/MediaBox [0 0 600 300]"));
        assert!(text.contains("/Width 1200 /Height 600"));
        assert!(text.contains("/Length 10"));
        assert!(text.ends_with("%%EOF"));

        // Verify startxref points directly at "xref\n".
        let startxref_marker = "startxref\n";
        let pos = text.rfind(startxref_marker).unwrap() + startxref_marker.len();
        let end = text[pos..].find('\n').unwrap() + pos;
        let xref_off: usize = text[pos..end].parse().unwrap();
        assert_eq!(&pdf[xref_off..xref_off + 5], b"xref\n");

        // Verify every object offset points to "<id> 0 obj\n".
        let xref_body = String::from_utf8_lossy(&pdf[xref_off..]);
        let lines: Vec<&str> = xref_body.lines().collect();
        for id in 1..=5 {
            let off: usize = lines[id + 2][..10].parse().unwrap();
            let prefix = format!("{id} 0 obj\n");
            assert_eq!(&pdf[off..off + prefix.len()], prefix.as_bytes());
        }
    }
}
