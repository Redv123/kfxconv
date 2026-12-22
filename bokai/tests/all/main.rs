//! Every integration test, in one binary: one link instead of one per file.

mod common;
mod misordered_epub;

#[cfg(feature = "validate")]
mod azw3_epub_export;
mod azw3_huffcdic;
mod epub_flat_toc_repair;
mod epub_generated_content;
mod epub_nav_toc;
mod epub_package_assets;
mod epub_package_cover;
mod epub_percent_encoded_href;
mod epub_popup_footnotes;
mod epub_single_cover;
#[cfg(feature = "validate")]
mod epub_spine_reorder;
mod epub_toc_declared_order;
mod kfx_chapter_summary;
mod kfx_data_eid_placement;
mod kfx_font_extraction;
mod kfx_horizontal_text_styles;
mod kfx_location_map;
mod kfx_page_boxes;
#[cfg(feature = "pdf")]
mod kfx_pdf_pages;
mod kfx_reading_positions;
mod kfx_round_trip_fidelity;
mod kfx_snapshots;
mod kfx_source_elements;
mod kfx_source_text;
mod kfx_vertical_text_styles;
mod kfx_zip_import;
mod krds_sidecar;
mod link_resolution;
mod normalized_export;
mod table_cell_spans;
#[cfg(feature = "validate")]
mod validate_source_kfx;
