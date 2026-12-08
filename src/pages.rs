pub fn parse(input: &str, count: usize) -> Result<Vec<usize>, String> {
    if count == 0 {
        return Err("文档没有可用页面。".into());
    }
    if input.trim().is_empty() {
        return Ok((0..count).collect());
    }
    let mut pages = Vec::new();
    for group in input.split([',', '，']) {
        let (first, last) = group.split_once(['-', '–']).unwrap_or((group, group));
        let number = |value: &str| {
            let value = value.trim();
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("请输入有效页码，例如 1-3, 5, 8-6。".to_owned());
            }
            value
                .parse::<usize>()
                .ok()
                .filter(|page| (1..=count).contains(page))
                .ok_or_else(|| format!("页码应在 1 至 {count} 之间。"))
        };
        let first = number(first)?;
        let last = number(last)?;
        if pages.len() + first.abs_diff(last) + 1 > count.max(10_000) {
            return Err("选择的页面过多。".into());
        }
        if first <= last {
            pages.extend(first - 1..last);
        } else {
            pages.extend((last - 1..first).rev());
        }
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn preserves_order_and_duplicates() {
        assert_eq!(
            parse("1–3， 5, 8-6, 1", 8).unwrap(),
            [0, 1, 2, 4, 7, 6, 5, 0]
        );
        assert_eq!(parse("  ", 3).unwrap(), [0, 1, 2]);
    }

    #[test]
    fn rejects_invalid_inputs() {
        for input in ["0", "9", "+1", "1-", "1,,2", "1-2-3"] {
            assert!(parse(input, 8).is_err(), "{input}");
        }
        assert!(parse("", 0).is_err());
    }
}
