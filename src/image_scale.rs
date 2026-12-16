use image::RgbaImage;

pub fn fit(width: u32, height: u32, limit: (u32, u32)) -> (u32, u32) {
    if width <= limit.0 && height <= limit.1 {
        return (width, height);
    }
    let (w, h, max_w, max_h) = (
        u64::from(width),
        u64::from(height),
        u64::from(limit.0),
        u64::from(limit.1),
    );
    if w * max_h > h * max_w {
        (limit.0, ((h * max_w + w / 2) / w).max(1) as u32)
    } else {
        (((w * max_h + h / 2) / h).max(1) as u32, limit.1)
    }
}

// Each destination sample integrates the overlapping source pixels. Coordinates are
// measured in 1/destination-length units, so no per-pixel floating point is needed.
#[derive(Clone, Copy)]
struct Span {
    first: usize,
    last: usize,
    leading: u32,
    trailing: u32,
}

fn spans(source: u32, destination: u32) -> Vec<Span> {
    (0..destination)
        .map(|index| {
            let start = index * source;
            let end = start + source;
            let first = start / destination;
            let last = (end - 1) / destination;
            Span {
                first: first as usize,
                last: last as usize,
                leading: (first + 1) * destination - start,
                trailing: end - last * destination,
            }
        })
        .collect()
}

fn sample(start: &[u8], step: usize, span: Span, source: u32, scale: u32) -> [u8; 4] {
    let mut sum = [0u32; 4];
    for i in span.first..=span.last {
        let weight = if i == span.first {
            span.leading
        } else if i == span.last {
            span.trailing
        } else {
            scale
        };
        let pixel = &start[i * step..][..4];
        for (sum, value) in sum.iter_mut().zip(pixel) {
            *sum += u32::from(*value) * weight;
        }
    }
    sum.map(|value| ((value + source / 2) / source) as u8)
}

pub fn reduce(image: RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (source_width, source_height) = image.dimensions();
    let intermediate = if width == source_width {
        image
    } else {
        let spans = spans(source_width, width);
        let mut reduced = RgbaImage::new(width, source_height);
        for (input, output) in image
            .as_raw()
            .chunks_exact(source_width as usize * 4)
            .zip(reduced.as_mut().chunks_exact_mut(width as usize * 4))
        {
            for (pixel, span) in output.chunks_exact_mut(4).zip(&spans) {
                pixel.copy_from_slice(&sample(input, 4, *span, source_width, width));
            }
        }
        reduced
    };
    if height == source_height {
        return intermediate;
    }
    let step = width as usize * 4;
    let mut result = RgbaImage::new(width, height);
    for (row, span) in result
        .as_mut()
        .chunks_exact_mut(step)
        .zip(spans(source_height, height))
    {
        for (column, pixel) in row.chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&sample(
                &intermediate.as_raw()[column * 4..],
                step,
                span,
                source_height,
                height,
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn integrates_fractional_pixel_coverage_and_preserves_alpha() {
        let source = RgbaImage::from_fn(3, 3, |x, y| {
            Rgba([(x * 120) as u8, (y * 120) as u8, 67, 255])
        });
        let output = reduce(source, 2, 2);
        assert_eq!(output.get_pixel(0, 0).0, [40, 40, 67, 255]);
        assert_eq!(output.get_pixel(1, 1).0, [200, 200, 67, 255]);
        assert_eq!(fit(2926, 1280, (1920, 1920)), (1920, 840));
        assert_eq!(fit(1280, 3234, (1920, 1920)), (760, 1920));
    }
}
