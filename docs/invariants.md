# Invariants

An invariant is a statement that must hold for every value the program can
produce, not only for the example in a bug report. This page names the ones the
window and the harness rely on, how each is enforced, and how it is checked.
"Property" means a generated-input test; "unit" means an example that pinned a
specific past bug; "not machine-checked" is stated rather than implied.

## Drawing

| Invariant | Enforced by | Checked by |
|---|---|---|
| Every byte range drawn from a link, a file name or a `devd://` address is inside its string and on a UTF-8 character boundary. | `links::find` trims by `char_indices`; `ui/markdown` maps marks from those ranges. | Property: `every_link_range_is_a_character_boundary_inside_the_text` in `crates/devd-app-core/tests/properties.rs`, and `presented_chip_ranges_are_character_boundaries_in_the_drawn_text` in `crates/devd-app/src/ui/links.rs`. |
| Ranges are in order and do not overlap. | `find` scans left to right and never rewinds; `present` skips a range that starts before the previous end. | Same property test. |
| A text layout's positions are read only after that layout has been prepainted. | The mark canvas computes `position_for_index` in its **paint** closure; the text element is prepainted before any paint. | Reproduced and fixed in 0.45.5 (`crates/devd-app/src/ui/markdown.rs`); the route `/assistant/<id>` for the failing conversation is the regression case. |
| A Markdown table's head, alignment and every row have the same number of cells. | `markdown::parse` only emits a table when `head.len() == align.len()` and resizes rows. | Property: `markdown_parsing_is_total_and_keeps_its_shape`. |
| Parsing any generated Markdown never panics. | All slicing is by character count or by a checked prefix. | Same property test, 6,000 generated documents. |
| A file the text reader cannot represent is never sent through it. | A known binary extension, a NUL byte or invalid UTF-8 selects the binary view; a picture is checked by its header bytes. | Unit: `binary_files_are_not_offered_to_the_text_reader`, `a_picture_is_checked_by_its_bytes_not_only_its_name`. |
| A document preview is text read from the archive or content stream, never markup that runs. | `ui/documents.rs` strips tags, leaves `<script>`/`<style>` out, decodes entities and caps the result; a PDF contributes only the strings its content streams draw. | Unit: `an_epub_reads_its_chapters_and_leaves_scripts_out`, `a_word_document_reads_its_paragraphs_and_entities`, `slides_and_sheets_read_their_text_and_a_bad_archive_is_not_a_crash`, `a_long_document_is_capped_at_a_character_boundary`, `a_pdf_reads_the_strings_its_content_stream_draws`, `a_compressed_pdf_is_decompressed_and_a_fake_pdf_is_refused`. |
| A document preview is read at most once per file version while the page is open. | `ProjectUi.preview` is keyed by path, size and modification time; `preview_for` reuses a match and stores a miss. | Unit: `a_document_preview_is_read_once_per_file_version`; timing probe: `a_cached_preview_beats_rereading_a_large_document`. |
| A Markdown preview is parsed at most once per source while it is open. | `ProjectUi.md` keeps the source text and its blocks; `parsed_for` reuses an exact match. | Unit: `a_markdown_preview_is_parsed_once_per_source`; timing probe: `a_cached_markdown_parse_beats_reparsing_a_large_readme`. |
| A delimited preview round-trips quoted fields and never exceeds its row, column or cell limits; an unclosed quote is kept and marked as a part. | `table::parse` tracks quoting and enforces `MAX_ROWS`, `MAX_COLUMNS` and `MAX_CELL_CHARS`; the viewer shows a truncated notice. | Property: `a_quoted_export_round_trips_through_the_parser` (1,000 generated tables) and `every_generated_table_stays_inside_its_limits` (2,000 generated texts) in `crates/devd-app-core/src/table.rs`. |
| A mark on a picture is stored in the picture's pixels, and every painted pixel lies inside the picture and within its stroke. | `annotate::fit` letterboxes the view, `to_image` refuses the margin, `arrow` clips its tip and head, and `rasterize` bounds every write. | Property: `a_point_in_the_letterbox_is_not_on_the_picture`, `an_arrow_is_clipped_to_the_picture`, `a_stroke_changes_only_the_pixels_it_covers` and `an_arrow_paints_its_shaft_and_never_writes_outside` in `crates/devd-app-core/src/annotate.rs`. |
| An eraser tap removes at most the topmost mark under it, and a tap on empty picture changes nothing. | `annotate::hit` measures the distance to the mark with a small slack; `erase` removes the last mark that hits. | Unit: `an_eraser_removes_the_mark_under_it_and_nothing_else`; property: `a_generated_tap_erases_at_most_one_mark` (1,000 taps). |
| A text label is placed inside the picture, paints only inside its bounds, and the overlay and saved PNG use the same glyphs. | `annotate::label` sizes the label down to fit and clamps its anchor; `rasterize` and the window both read `glyph`. | Property: `a_label_is_placed_inside_the_picture` (2,000 generated labels) and `a_text_mark_paints_inside_its_bounds_and_can_be_hit`; unit: `every_printable_character_has_a_glyph`. |
| A zoom or pan moves the picture and the point mapping together. | `annotate::zoomed` scales and offsets the fitted rectangle; `to_image` uses the result. | Unit: `zoom_and_pan_move_the_mapping_with_the_picture`. |
| A review comment names a range inside the file, quotes only those lines, and stays within its caps. | `review::normalize` orders and clamps the range; `excerpt` and `format` cut at the line/character limits and neutralize a backtick in the path. | Property: `a_selection_is_clamped_swapped_and_never_empty_in_a_file_with_lines`, `a_quote_keeps_only_the_selected_lines_and_its_caps`, `the_message_names_the_file_and_range_and_keeps_its_budget` in `crates/devd-app-core/src/review.rs`. |
| A file kind is chosen by its whole name, not a substring, and a large preview shows a bounded first chunk. | `is_font`/`is_binary` read the final extension; the Markdown branch shows 200 blocks then a “Show more” button. | Unit: `fonts_are_known_by_extension`; the preview path is compiled and drawn by the window. |
| A device screenshot is a fixed `adb` read, returns a PNG, and only a person can ask for it. | `device.screenshot` is `human_only`, validates the PNG header and a 32 MB limit, and the pane sends no input to the device. | Unit: `a_device_name_cannot_leave_its_folder_or_lose_its_identity` in `devd-stacks`; `a_png_becomes_a_picture_and_junk_is_refused` in `devd-app`. |
| A tap is inside the picture, not in a letterbox margin, and uses the device's own pixels. | `device_point` maps through the fitted image; `device.tap` sends a fixed `adb shell input tap` and is human-only. | Unit: `a_point_in_the_margin_is_not_a_tap_on_the_device`; property: `every_tap_that_lands_stays_inside_the_picture`. |
| Typed text is one quoted shell argument and a key is from a named allowlist. | `device_text_arg` quotes `'`, maps spaces to `%s` and refuses control characters; `device_key_code` maps names to Android codes. | Unit: `device_text_is_one_quoted_argument_and_keys_are_named_codes`. |
| A scroll is a bounded swipe inside the picture and in the direction of the content. | `scroll_swipe` bounds the travel and clamps it to the picture; `device.swipe` clamps the duration. | Unit: `a_wheel_turn_is_a_bounded_swipe_and_an_edge_still_moves`. |
| Every crumb is an ancestor of the open file, and the last is the file. | `crumb_paths` folds both separators into one list; `breadcrumbs` only makes the ancestors buttons. | Unit: `every_crumb_is_an_ancestor_of_the_file`. |
| Reading a diff, or computing one between two texts, never panics and never emits an empty hunk. | `diff::parse` and `diff::between` only emit hunks with lines; both accept arbitrary text. | Property: `diffs_are_total_over_generated_text`, 2,000 generated pairs. |
| A merge passes an untouched side through byte-for-byte, makes an identical change once, and names a real region of the base in a conflict. | `merge3::merge` computes each side's edits against the base; an empty edit list on one side returns the other. | Property: `a_merge_passes_an_untouched_side_through_unchanged`, 1,500 generated triples. |
| Clipping shortens by characters and never emits a control character. | `truncate` and `head` sanitise first and take `chars()`. | Property: `clipping_is_character_safe_and_never_passes_a_control_character` in `crates/devd-tui/src/view.rs`, 2,000 generated strings. |

## Routing and state

| Invariant | Enforced by | Checked by |
|---|---|---|
| `Route::path()` followed by `Route::parse()` returns the same address. | `path` encodes each selection and `parse` decodes it. | Property: `written_addresses_round_trip_through_the_router`; the window/server contract test (`crates/devd-server/tests/ui_contract.rs`) checks the screens' addresses. |
| A conversation's events are deduplicated by id when a page is read twice. | `applyThread` and the log reader only append an event with `id > last_id`. | Unit tests in `crates/devd-app/src/screens/assistant.rs`; the browser client has the same rule. |
| A conversation's parsed Markdown is parsed once per logged event, not once per refold. | `ParseCache` in `Transcript`; optimistic rows (`id == 0`) are not cached. | Unit: `assistant_text_is_parsed_once_across_refolds`. |

## Agents and approvals

| Invariant | Enforced by | Checked by |
|---|---|---|
| An agent cannot approve its own operation. | The approval service records the decider and refuses an agent actor for a decision. | Unit tests in `crates/devd-core`'s approval module and the HTTP approval tests. |
| An approval matches the exact plan it was granted for. | The stored plan hash is compared; changed arguments do not match. | Unit tests in the approval store. |
| Two calls with the same arguments have one identity, and two different calls do not. | `util::args_identity` hashes canonical JSON (sorted keys, no insignificant whitespace); approvals, idempotency keys and `tool_calls` all call it. | Property: `argument_identity_is_a_stable_canonical_hash` and `different_arguments_do_not_share_an_identity` in `crates/devd-core/tests/properties.rs`. |
| A host's certificate and key are two files, and two hosts do not share one. | `cert_path_for_host` and `key_path_for_host` use the host as the file name rather than `Path::with_extension`. | Property: `every_valid_host_keeps_its_own_certificate_and_key` in `crates/devd-services/src/tls.rs`. |
| A task is accepted only on recorded evidence, never on the model's claim. | `devd-agent`'s completion check reads evidence rows. | Tests in `crates/devd-agent`; see [`runs.md`](runs.md). |
| Two non-isolated writers never run at once in one project. | The scheduler and the project write lease. | Unit tests in the team scheduler; the lease has an expiry and fencing value. |
| A conversation's tools run only inside its project or worktree. | Every file and command capability is handed the conversation's working folder and refuses paths outside it. | Tests in `devd-agent`'s tool dispatch and the path guard. |
| A path a file tool may open is absolute, keeps no `..`, and stays inside the configured roots. | `fs::authorize` refuses a relative path and any `ParentDir` component before checking the roots. | Property: `no_generated_path_escapes_the_configured_roots`, 2,000 generated paths in `crates/devd-agent/src/fs.rs`. |
| An argument is quoted for `cmd.exe` only when cmd would otherwise change it, and never when quoting cannot protect it. | `exec::cmd_quotes` requires a cmd metacharacter and the absence of `"`, `%` and `!`; `push_args` uses it for `.bat`/`.cmd` shims. | Property: `only_an_argument_cmd_could_change_is_quoted`, 3,000 generated arguments in `crates/devd-stacks/src/exec.rs`. |

## Honest gaps

These are believed but **not yet machine-checked**, so they are listed here rather
than assumed:

* The paint-order invariant is enforced by construction in one function, not by a
  test that renders every widget. A future canvas that reads a sibling's layout in
  `prepare` would fail the same way. A headless GPUI render test is the right next
  step.
* The link property tests generate from a corpus plus random code points; they are
  not a proof over every Unicode string. They do cover the boundary class that
  panics (multi-byte characters, drive letters, `%20`, punctuation).
* The approval and scheduler invariants rely on example tests rather than a
  generated model of interleavings. A state-machine property test of the approval
  queue is not written yet.
* The argument-identity property checks canonicalisation and separation over
  generated values; it does not prove SHA-256 collision resistance. A collision
  would defeat it, and that is an assumption about the hash, not a theorem.
* The certificate property generates valid ASCII labels. A hostile or non-ASCII
  hostname is refused by `validate_hostname` before it can name a file, and that
  refusal is example-tested, not generated.
