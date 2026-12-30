//! Pass 5: Normalize Table Structure

use crate::model::{Chapter, Node, NodeId, Role};

/// Give each table a `TableHead` / `TableBody` structure.
pub fn normalize_table_structure(chapter: &mut Chapter) {
    // Table nodes, collected ahead of the rewrite
    let tables: Vec<NodeId> = (0..chapter.node_count())
        .filter_map(|i| {
            let id = NodeId(i as u32);
            chapter.node(id).and_then(|node| {
                if node.role == Role::Table {
                    Some(id)
                } else {
                    None
                }
            })
        })
        .collect();

    for table_id in tables {
        hoist_column_group(chapter, table_id);
        normalize_single_table(chapter, table_id);
        sink_table_foot(chapter, table_id);
    }
}

/// Move a table's column group to be its first child.
fn hoist_column_group(chapter: &mut Chapter, table_id: NodeId) {
    let mut found = None;
    for section in chapter.children(table_id).collect::<Vec<_>>() {
        if chapter.node(section).map(|n| n.role) == Some(Role::ColumnGroup) {
            // The group is a direct child of the table.
            found = Some((table_id, section));
            break;
        }
        if let Some(group) = chapter
            .children(section)
            .find(|c| chapter.node(*c).map(|n| n.role) == Some(Role::ColumnGroup))
        {
            found = Some((section, group));
            break;
        }
    }
    let Some((parent, group)) = found else {
        return;
    };
    if chapter.node(table_id).and_then(|n| n.first_child) == Some(group) {
        return;
    }
    detach_child(chapter, parent, group);
    let old_first = chapter.node(table_id).and_then(|n| n.first_child);
    if let Some(g) = chapter.node_mut(group) {
        g.parent = Some(table_id);
        g.next_sibling = old_first;
    }
    if let Some(t) = chapter.node_mut(table_id) {
        t.first_child = Some(group);
    }
}

/// Move a table's `<tfoot>` behind its other sections: HTML 4 has it written
/// ahead of the `<tbody>`, and it renders last either way.
fn sink_table_foot(chapter: &mut Chapter, table_id: NodeId) {
    let sections: Vec<NodeId> = chapter.children(table_id).collect();
    let Some(foot) = sections
        .iter()
        .copied()
        .find(|s| chapter.node(*s).map(|n| n.role) == Some(Role::TableFoot))
    else {
        return;
    };
    let Some(&last) = sections.last().filter(|last| **last != foot) else {
        return;
    };
    detach_child(chapter, table_id, foot);
    if let Some(f) = chapter.node_mut(foot) {
        f.next_sibling = None;
    }
    if let Some(l) = chapter.node_mut(last) {
        l.next_sibling = Some(foot);
    }
}

/// Unlink `child` from `parent`'s sibling chain, leaving the chain intact.
fn detach_child(chapter: &mut Chapter, parent: NodeId, child: NodeId) {
    let next = chapter.node(child).and_then(|n| n.next_sibling);
    if chapter.node(parent).and_then(|n| n.first_child) == Some(child) {
        if let Some(p) = chapter.node_mut(parent) {
            p.first_child = next;
        }
        return;
    }
    let mut cur = chapter.node(parent).and_then(|n| n.first_child);
    while let Some(c) = cur {
        if chapter.node(c).and_then(|n| n.next_sibling) == Some(child) {
            if let Some(prev) = chapter.node_mut(c) {
                prev.next_sibling = next;
            }
            return;
        }
        cur = chapter.node(c).and_then(|n| n.next_sibling);
    }
}

/// Normalize a single table's structure.
fn normalize_single_table(chapter: &mut Chapter, table_id: NodeId) {
    // Check if table has TableHead or TableBody children
    let has_section_wrapper = chapter.children(table_id).any(|child_id| {
        chapter
            .node(child_id)
            .map(|n| matches!(n.role, Role::TableHead | Role::TableBody | Role::TableFoot))
            .unwrap_or(false)
    });

    if has_section_wrapper {
        // The table has its sections
        return;
    }

    // The sections made here inherit from the table and draw no box, as CSS's
    // anonymous ones do; unstyled, they would reset the table's text to defaults.
    let section_style = chapter
        .node(table_id)
        .and_then(|n| chapter.styles.get(n.style))
        .map(crate::style::inherit_from_parent)
        .map(|style| chapter.styles.intern(style))
        .unwrap_or_default();
    let section = |role| Node {
        style: section_style,
        ..Node::new(role)
    };

    // Collect all table rows, separating header rows from body rows
    // A row is a "header row" if ALL its cells are header cells (th)
    // `leading` holds the captions and the column group, which stay the table's.
    let mut leading: Vec<NodeId> = Vec::new();
    let mut header_rows: Vec<NodeId> = Vec::new();
    let mut body_rows: Vec<NodeId> = Vec::new();

    for row_id in chapter.children(table_id).collect::<Vec<_>>() {
        let role = chapter.node(row_id).map(|n| n.role);
        if matches!(role, Some(Role::ColumnGroup | Role::Caption)) {
            leading.push(row_id);
            continue;
        }
        let is_header_row = is_table_header_row(chapter, row_id);
        if is_header_row {
            header_rows.push(row_id);
        } else {
            body_rows.push(row_id);
        }
    }

    // Header rows go under a TableHead

    // Table's children are re-added under the section wrappers
    if let Some(table) = chapter.node_mut(table_id) {
        table.first_child = None;
    }

    // Create a TableBody wrapper for the body rows
    if !body_rows.is_empty() {
        let body_id = chapter.alloc_node(section(Role::TableBody));

        // Set body's first child
        if let Some(body) = chapter.node_mut(body_id) {
            body.first_child = Some(body_rows[0]);
        }

        // Link body rows as siblings
        for i in 0..body_rows.len() {
            if let Some(row) = chapter.node_mut(body_rows[i]) {
                row.next_sibling = body_rows.get(i + 1).copied();
            }
        }

        // Add body as child of table
        if let Some(table) = chapter.node_mut(table_id) {
            table.first_child = Some(body_id);
        }
    }

    // Create a TableHead wrapper for the header rows
    if !header_rows.is_empty() {
        let head_id = chapter.alloc_node(section(Role::TableHead));

        // Set head's first child
        if let Some(head) = chapter.node_mut(head_id) {
            head.first_child = Some(header_rows[0]);
        }

        // Link header rows as siblings
        for i in 0..header_rows.len() {
            if let Some(row) = chapter.node_mut(header_rows[i]) {
                row.next_sibling = header_rows.get(i + 1).copied();
            }
        }

        // Insert head before body (or as only child if no body)
        let current_first = chapter.node(table_id).and_then(|n| n.first_child);
        if let Some(head) = chapter.node_mut(head_id) {
            head.next_sibling = current_first;
        }
        if let Some(table) = chapter.node_mut(table_id) {
            table.first_child = Some(head_id);
        }
    }

    // A table with no rows takes an empty TableBody
    if header_rows.is_empty() && body_rows.is_empty() {
        let body_id = chapter.alloc_node(section(Role::TableBody));
        if let Some(table) = chapter.node_mut(table_id) {
            table.first_child = Some(body_id);
        }
    }

    // Put these back in front of the sections they must precede.
    for id in leading.into_iter().rev() {
        let current_first = chapter.node(table_id).and_then(|n| n.first_child);
        if let Some(node) = chapter.node_mut(id) {
            node.next_sibling = current_first;
        }
        if let Some(table) = chapter.node_mut(table_id) {
            table.first_child = Some(id);
        }
    }
}

/// Check if a table row contains only header cells (th).
fn is_table_header_row(chapter: &Chapter, row_id: NodeId) -> bool {
    let mut has_cells = false;
    let mut all_header = true;

    for cell_id in chapter.children(row_id) {
        if let Some(cell) = chapter.node(cell_id)
            && cell.role == Role::TableCell
        {
            has_cells = true;
            if !chapter.semantics.is_header_cell(cell_id) {
                all_header = false;
                break;
            }
        }
    }

    // Row is a header row if it has cells and all are header cells
    has_cells && all_header
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NodeId;

    // A `<colgroup>` swept into an inferred `<tbody>` is hoisted back out.
    #[test]
    fn a_column_group_swept_into_a_section_returns_to_the_table() {
        let mut chapter = Chapter::new();
        let table = chapter.alloc_node(Node::new(Role::Table));
        chapter.append_child(NodeId::ROOT, table);
        let body = chapter.alloc_node(Node::new(Role::TableBody));
        chapter.append_child(table, body);
        let group = chapter.alloc_node(Node::new(Role::ColumnGroup));
        chapter.append_child(body, group);
        let col = chapter.alloc_node(Node::new(Role::Column));
        chapter.append_child(group, col);
        let row = chapter.alloc_node(Node::new(Role::TableRow));
        chapter.append_child(body, row);

        normalize_table_structure(&mut chapter);

        let table_children: Vec<Role> = chapter
            .children(table)
            .filter_map(|c| chapter.node(c).map(|n| n.role))
            .collect();
        assert_eq!(
            table_children,
            vec![Role::ColumnGroup, Role::TableBody],
            "the column group leads the table"
        );
        assert_eq!(
            chapter.children(body).count(),
            1,
            "the section keeps only its row"
        );
        assert_eq!(
            chapter.children(group).next(),
            Some(col),
            "the group keeps its columns"
        );
    }

    /// `<tfoot>` written ahead of `<tbody>` moves behind it.
    #[test]
    fn a_leading_table_foot_moves_behind_the_body() {
        let mut chapter = Chapter::new();
        let table = chapter.alloc_node(Node::new(Role::Table));
        chapter.append_child(NodeId::ROOT, table);
        for role in [Role::TableHead, Role::TableFoot, Role::TableBody] {
            let section = chapter.alloc_node(Node::new(role));
            chapter.append_child(table, section);
        }

        normalize_table_structure(&mut chapter);

        let roles: Vec<Role> = chapter
            .children(table)
            .filter_map(|c| chapter.node(c).map(|n| n.role))
            .collect();
        assert_eq!(roles, [Role::TableHead, Role::TableBody, Role::TableFoot]);
    }

    /// A group in the right place is left alone, and the body made behind it
    /// inherits the table's text but not its box.
    #[test]
    fn a_leading_column_group_is_untouched() {
        use crate::style::{ComputedStyle, Length, WritingMode};
        let text = ComputedStyle {
            writing_mode: WritingMode::VerticalRl,
            ..Default::default()
        };
        let mut chapter = Chapter::new();
        let mut table = Node::new(Role::Table);
        table.style = chapter.styles.intern(ComputedStyle {
            margin_top: Length::Em(1.0),
            ..text.clone()
        });
        let table = chapter.alloc_node(table);
        chapter.append_child(NodeId::ROOT, table);
        let group = chapter.alloc_node(Node::new(Role::ColumnGroup));
        chapter.append_child(table, group);
        let row = chapter.alloc_node(Node::new(Role::TableRow));
        chapter.append_child(table, row);

        normalize_table_structure(&mut chapter);

        assert_eq!(chapter.node(table).and_then(|n| n.first_child), Some(group));
        let body = chapter
            .children(table)
            .nth(1)
            .and_then(|b| chapter.node(b))
            .unwrap();
        assert_eq!(body.role, Role::TableBody);
        assert_eq!(chapter.styles.get(body.style), Some(&text));
    }
}
