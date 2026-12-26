//! The name a port is shown by.

/// The name to show for a port: its `name`, else its `id`, with the `manufacturer` before it when
/// the name does not already hold it. A name is for display only: the port is identified by its id.
pub(super) fn display_name(name: Option<&str>, manufacturer: Option<&str>, id: &str) -> String {
    let name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(id);
    match manufacturer
        .map(str::trim)
        .filter(|maker| !maker.is_empty())
    {
        Some(maker) if !name.contains(maker) => format!("{maker} {name}"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests;
