use super::*;
use core::prelude::v1::test;
use expenses_track::storage::Entry;
use std::sync::Arc;

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
}

#[test]
fn caption_regions_stay_above_overlays() {
    with_window(|_, view, cx| {
        for (width, height) in [(720., 550.), (1024., 600.), (1440., 900.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            for key in ["ctrl-3", "escape", "ctrl-n"] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                let mut left = px(0.);
                for id in ["win-drag", "win-min", "win-max", "win-close"] {
                    let b = cx.debug_bounds(id).unwrap();
                    assert_eq!(b.left(), left);
                    assert_eq!(b.top(), px(0.));
                    assert_eq!(b.bottom(), px(34.));
                    if id != "win-drag" {
                        assert_eq!(b.size.width, px(46.));
                    }
                    left = b.right();
                }
                assert_eq!(left, px(width));
                if key == "ctrl-3" {
                    let panel = cx.debug_bounds("assistant-float").unwrap();
                    assert!(
                        panel.top() >= px(34.)
                            && panel.right() <= px(width)
                            && panel.bottom() <= px(height),
                        "{panel:?}"
                    );
                }
            }
            assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx))));
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.draft.as_ref().unwrap().exit_prompt()));
            click(cx, "discard");
        }
    })
}
#[test]
fn assistant_reset_keeps_manual_handoff() {
    with_window(|_, view, cx| {
        click(cx, "nav-2");
        cx.simulate_input("午餐 32 元");
        click(cx, "assistant-reset");
        view.read_with(cx, |s, _| {
            assert!(s.assistant.message.contains("已清空回复"))
        });
        click(cx, "ai-manual");
        view.read_with(cx, |s, _| assert!(s.draft.is_some()));
    });
}
#[test]
fn assistant_restores_search_input() {
    with_window(|_, view, cx| {
        click(cx, "nav-1");
        cx.simulate_keystrokes("ctrl-f");
        cx.run_until_parked();
        cx.simulate_input("晚");
        for mouse in [false, true] {
            if mouse {
                click(cx, "nav-2")
            } else {
                cx.simulate_keystrokes("ctrl-3");
                cx.run_until_parked();
            }
            cx.simulate_keystrokes("tab shift-tab ctrl-n");
            cx.run_until_parked();
            cx.simulate_input("问");
            view.read_with(cx, |s, _| assert!(s.draft.is_none()));
            if mouse {
                click(cx, "assistant-close")
            } else {
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
            }
            cx.simulate_input("饭");
            cx.run_until_parked();
            view.read_with(cx, |s, cx| {
                assert_eq!(
                    s.filters.keyword.read(cx).text(),
                    if mouse { "晚饭饭" } else { "晚饭" }
                )
            });
        }
        view.read_with(cx, |s, cx| {
            assert_eq!(s.assistant.retained_input(cx), "问问");
            assert_eq!(s.filters.keyword.read(cx).text(), "晚饭饭");
            assert!(s.applied == Filter::default());
        });
    })
}
#[test]
fn assistant_multiline_input() {
    with_window(|_, view, cx| {
        click(cx, "nav-2");
        cx.simulate_input("午餐");
        cx.simulate_keystrokes("shift-enter");
        cx.simulate_input("32 元");
        cx.run_until_parked();
        assert!(cx.debug_bounds("assistant-query").unwrap().size.height >= px(80.));
        view.read_with(cx, |s, cx| {
            assert_eq!(s.assistant.retained_input(cx), "午餐\n32 元")
        });
    });
}
#[test]
fn assistant_wrap_and_double_click() {
    with_window(|_, view, cx| {
        click(cx, "nav-2");
        let text = "午餐32元🍜abc".repeat(36);
        cx.simulate_input(&text);
        cx.run_until_parked();
        view.read_with(cx, |s, cx| {
            assert_eq!(s.assistant.retained_input(cx), text);
            assert!(s.assistant.visual_rows(cx) > 3);
        });
        let position = cx.debug_bounds("assistant-query").unwrap().center();
        cx.simulate_click(position, Default::default());
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.simulate_input("替换");
        cx.run_until_parked();
        view.read_with(cx, |s, cx| {
            assert_eq!(s.assistant.retained_input(cx), "替换");
            assert_eq!(s.assistant.visual_rows(cx), 1);
        });
    });
}
#[test]
fn escape_note_only_requires_confirmation() {
    with_window(|worker, view, cx| {
        click(cx, "new-entry");
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        cx.simulate_input("午饭");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        // Finish the 160 ms entry transition on the same clock used by Render.
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(200));
        view.update(cx, |s, cx| {
            assert_eq!(
                s.overlays
                    .entry
                    .sample(true, cx.background_executor().now()),
                (1., false)
            );
            cx.notify();
        });
        cx.run_until_parked();
        // Modal separately animates its top margin on the widget's wall clock.
        std::thread::sleep(gpui_widgets::motion::mid_duration());
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let bounds = cx.debug_bounds("confirm-discard").unwrap();
        assert!(cx.debug_bounds("tip-Enter").is_none());
        for ms in [150, 400] {
            cx.simulate_modifiers_change(Modifiers {
                control: true,
                ..Default::default()
            });
            cx.run_until_parked();
            cx.background_executor
                .advance_clock(std::time::Duration::from_millis(ms));
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("tip-Enter").is_some(), ms == 400);
            assert_eq!(cx.debug_bounds("confirm-discard").unwrap(), bounds);
            cx.simulate_modifiers_change(Default::default());
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(!s.keys.visible));
            cx.background_executor
                .advance_clock(std::time::Duration::from_millis(40));
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
            assert!(cx.debug_bounds("tip-Enter").is_none());
        }
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
    });
}
#[test]
fn outside_and_discard_share_guard() {
    with_window(|worker, view, cx| {
        click(cx, "new-entry");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        let outside = |cx: &mut VisualTestContext| {
            cx.simulate_click(gpui::point(px(30.), px(100.)), Default::default());
            cx.run_until_parked();
        };
        click(cx, "new-entry");
        outside(cx);
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        click(cx, "new-entry");
        cx.simulate_input("17");
        outside(cx);
        click(cx, "keep-editing");
        click(cx, "review");
        outside(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        click(cx, "discard");
        outside(cx);
        click(cx, "confirm-discard");
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
    });
}
#[test]
fn overlay_exit_reverses_and_cannot_save_twice() {
    with_window(|worker, view, cx| {
        let advance = |cx: &mut VisualTestContext, ms| {
            cx.background_executor
                .advance_clock(std::time::Duration::from_millis(ms));
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
        };
        click(cx, "nav-2");
        advance(cx, 180);
        click(cx, "assistant-close");
        assert!(cx.debug_bounds("assistant-exit").is_some());
        cx.simulate_keystrokes("ctrl-3");
        cx.run_until_parked();
        advance(cx, 200);
        assert!(cx.debug_bounds("assistant-float").is_some());
        click(cx, "assistant-close");
        advance(cx, 150);
        assert!(cx.debug_bounds("assistant-exit").is_none());
        click(cx, "new-entry");
        cx.simulate_input("15");
        click(cx, "review");
        advance(cx, 200);
        click(cx, "done");
        assert!(cx.debug_bounds("entry-exit").is_some());
        click(cx, "done");
        advance(cx, 160);
        assert!(cx.debug_bounds("entry-exit").is_none());
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            1
        );
    });
}
#[test]
fn assistant_outside_click_only_dismisses() {
    with_window(|_, view, cx| {
        click(cx, "nav-2");
        cx.simulate_input("午餐 32 元");
        cx.run_until_parked();
        let p = cx.debug_bounds("assistant-float").unwrap().origin;
        cx.simulate_click(p + point(px(30.), px(24.)), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("assistant-float").is_some());
        click(cx, "new-entry");
        cx.run_until_parked();
        assert!(cx.debug_bounds("assistant-float").is_none());
        view.read_with(cx, |s, cx| {
            assert!(s.draft.is_none());
            assert_eq!(s.assistant.retained_input(cx), "午餐 32 元");
        });
    });
}
#[test]
fn assistant_overlay_keeps_page() {
    with_window(|_, view, cx| {
        for id in ["nav-0", "nav-1", "nav-3", "nav-4"] {
            click(cx, id);
            let page = view.read_with(cx, |s, _| s.page);
            click(cx, "nav-2");
            assert!(cx.debug_bounds("assistant-float").is_some());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("assistant-float").is_none());
            view.read_with(cx, |s, _| assert_eq!(s.page, page));
        }
    })
}
#[test]
fn launcher_clears_navigation() {
    with_window(|_, _, cx| {
        for (width, height) in [(720., 550.), (1440., 900.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            for id in ["nav-0", "nav-1", "nav-3", "nav-4"] {
                click(cx, id);
                let button = cx.debug_bounds("nav-2").unwrap();
                let last = cx.debug_bounds("nav-4").unwrap();
                assert!(
                    button.top() >= last.bottom() && button.bottom() <= px(height),
                    "{button:?} {last:?}"
                );
            }
        }
    })
}
#[test]
fn ctrl_hold_hints() {
    with_window(|_, view, cx| {
        use std::time::Duration;
        cx.run_until_parked();
        let before = cx.debug_bounds("nav-3").unwrap();
        let stable = |cx: &mut VisualTestContext| {
            ["nav-2", "toolbar-search"].map(|id| cx.debug_bounds(id).unwrap())
        };
        let layout = stable(cx);
        for ms in [150, 400] {
            cx.simulate_modifiers_change(Modifiers {
                control: true,
                ..Default::default()
            });
            cx.run_until_parked();
            cx.background_executor
                .advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(
                    (s.keys.timer.is_some(), s.keys.visible, s.hints()),
                    (true, ms == 400, ms == 400)
                )
            });
            assert_eq!(cx.debug_bounds("tip-Ctrl+4").is_some(), ms == 400);
            assert_eq!(cx.debug_bounds("nav-3").unwrap(), before);
            assert_eq!(stable(cx), layout);
            cx.simulate_modifiers_change(Default::default());
            cx.background_executor
                .advance_clock(Duration::from_millis(400));
            cx.run_until_parked();
            assert!(cx.debug_bounds("tip-Ctrl+4").is_none());
        }
    })
}
fn with_window(test: impl FnOnce(&Worker, &Entity<Desktop>, &mut VisualTestContext)) {
    with_fixture(|_| {}, test)
}
#[test]
#[ignore = "timing: run without concurrent tests"]
fn virtual_ui_p95_10k() {
    use std::time::{Duration, Instant};
    with_fixture(
        |path| {
            drop(expenses_track::storage::Ledger::open(path).unwrap());
            let db = rusqlite::Connection::open(path).unwrap();
            assert_eq!(db.execute("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<10000)
        INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note)
        SELECT printf('sample-%d',n),'expense',100,date('now','localtime','start of month',CASE WHEN n%2=0 THEN '0 months' ELSE '-1 month' END),
        (SELECT id FROM categories WHERE name='餐饮' AND direction='expense'),CASE WHEN n%4<2 THEN '午餐' ELSE '晚餐' END FROM seq",[]).unwrap(),10000);
        },
        |_, view, cx| {
            for filter in [false, true] {
                if filter {
                    click(cx, "nav-1");
                }
                let mut samples = Vec::new();
                for i in 0..32 {
                    let word = if i % 2 == 0 { "午餐" } else { "晚餐" };
                    if filter {
                        cx.update(|w, cx| {
                            view.update(cx, |s, cx| {
                                s.filters
                                    .keyword
                                    .update(cx, |t, cx| t.set_text(word.to_owned(), w, cx))
                            })
                        });
                        cx.run_until_parked();
                    }
                    let start = Instant::now();
                    click(
                        cx,
                        if filter {
                            "action-0"
                        } else if i % 2 == 0 {
                            "month-0"
                        } else {
                            "month-1"
                        },
                    );
                    let elapsed = start.elapsed();
                    view.read_with(cx, |s, _| {
                        assert!(!s.busy);
                        if filter {
                            assert_eq!(s.applied.keyword, word);
                            assert_eq!(s.pages, 167);
                            assert_eq!(s.rows.len(), 30);
                            assert!(s.rows.iter().all(|r| r.note == word));
                        } else {
                            assert_eq!(s.month, i % 2 - 1);
                            assert_eq!(s.overview.as_ref().unwrap().count, 5000);
                        }
                    });
                    if i >= 2 {
                        samples.push(elapsed);
                    }
                }
                samples.sort();
                println!("virtual filter={filter} P95 {:?}", samples[28]);
                assert!(samples[28] <= Duration::from_millis(500));
            }
        },
    );
}
fn with_fixture(
    seed: impl FnOnce(&std::path::Path),
    test: impl FnOnce(&Worker, &Entity<Desktop>, &mut VisualTestContext),
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // Parallel tests can observe the same Windows system clock tick.
    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "expenses-gpui-{}-{}-{}",
        NEXT_DIR.fetch_add(1, Ordering::Relaxed),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    seed(&dir.join("test.sqlite3"));
    let worker = Arc::new(Worker::start(dir.join("test.sqlite3")).unwrap());
    {
        let mut app = TestAppContext::single();
        app.update(gpui_widgets::text_area::bind_keys);
        let (view, cx) = app.add_window_view(|_, cx| {
            let mut s = Desktop {
                worker: Some(worker.clone()),
                month: 0,
                overview: None,
                stats: Default::default(),
                ledger_stats: Default::default(),
                rows: vec![],
                filters: Filters::new(cx),
                applied: Filter::default(),
                keys: Default::default(),
                page_motion: Default::default(),
                overlays: Default::default(),
                bulk: Default::default(),
                selected_row: None,
                ledger_scroll: Default::default(),
                pages: 1,
                catalog: Default::default(),
                busy: false,
                uncertain: false,
                status: String::new(),
                _entry_navigation: Desktop::entry_navigation(cx),
                draft: None,
                settings: settings::Settings::new(cx),
                assistant: assistant::Assistant::new(cx),
                import_page: Default::default(),
                input: None,
                page: Page::Overview,
                probe: false,
            };
            s.request(None, cx);
            s
        });
        cx.run_until_parked();
        test(&worker, &view, cx);
        app.quit();
    }
    Arc::try_unwrap(worker).ok().unwrap().shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn settings_responsive_sections() {
    with_window(|_, _, cx| {
        click(cx, "nav-4");
        assert!(cx.debug_bounds("prefs-info").is_some());
        click(cx, "prefs-models");
        for width in [720., 1024., 1440.] {
            cx.simulate_resize(gpui::size(px(width), px(720.)));
            cx.run_until_parked();
            let data = cx.debug_bounds("data-panel").unwrap();
            let model = cx.debug_bounds("config-switch").unwrap();
            assert!(model.right() <= px(width) && data.right() <= px(width));
            let column = cx.debug_bounds("model-column").unwrap();
            let key = cx.debug_bounds("key-guidance").unwrap();
            assert!(key.top() >= column.bottom() && key.right() <= px(width));
            if width >= 960. {
                assert!(model.right() <= column.left())
            } else {
                assert!(model.bottom() <= column.top())
            }
            if width < 960. {
                assert!(data.bottom() <= model.top())
            } else {
                assert!(data.right() <= model.left())
            }
        }
    })
}
#[test]
fn settings_sections_keep_rail_except_during_edits() {
    with_window(|_, _, cx| {
        click(cx, "nav-4");
        click(cx, "prefs-data");
        assert!(cx.debug_bounds("data-save").is_some());
        click(cx, "categories");
        click(cx, "toggle0");
        assert!(cx.debug_bounds("prefs-home").is_none());
        click(cx, "cat-back");
        click(cx, "prefs-models");
        assert!(cx.debug_bounds("config-switch").is_some());
        click(cx, "prefs-home");
        assert!(cx.debug_bounds("prefs-info").is_some());
    });
}
#[test]
fn settings_category_toggle() {
    with_window(|w, view, cx| {
        click(cx, "nav-4");
        cx.simulate_keystrokes("ctrl-g");
        cx.run_until_parked();
        for _ in 0..2 {
            assert!(cx.debug_bounds("cat-other").is_some());
            assert!(
                cx.debug_bounds("cat-add").unwrap().bottom()
                    <= cx.debug_bounds("cat-other").unwrap().top()
            );
            cx.simulate_keystrokes("f6");
            cx.run_until_parked();
        }
        click(cx, "toggle0");
        click(cx, "cat-back");
        assert!(w.catalog().unwrap().recv().unwrap().unwrap().items[0].active);
        for key in ["down", "f2", "f4"] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("cat-input").is_some());
        for key in ["escape", "up"] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        }
        for active in [false, true] {
            for key in ["f4", "ctrl-s"] {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
            }
            view.read_with(cx, |s, _| assert_eq!(s.catalog.items[0].active, active));
            assert_eq!(
                w.catalog().unwrap().recv().unwrap().unwrap().items[0].active,
                active
            );
        }
        for key in ["f6", "f9", "f6", "f9", "ctrl-s"] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        }
        view.read_with(cx, |s, _| assert!(s.settings.message.contains("不能为空")));
        for _ in 0..2 {
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("categories").is_some());
    });
}
#[test]
fn settings_backup_cancel_then_replace() {
    // Capture only this flow's output; parallel tests must not pollute the check.
    const MARKER: &str = "ET-fixture-secret-83c4d599";
    let check = |bytes: &[u8]| {
        for needle in [
            MARKER.as_bytes().to_vec(),
            MARKER.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        ] {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle),
                "检测到测试凭据泄露"
            );
        }
    };
    if std::env::var_os("ET_BACKUP_CAPTURE_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_ui::settings_backup_cancel_then_replace",
                "--nocapture",
            ])
            .env("ET_BACKUP_CAPTURE_CHILD", "1")
            .output()
            .unwrap();
        check(&out.stdout);
        check(&out.stderr);
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    with_window(|w, view, cx| {
        use expenses_track::{
            ai::Protocol,
            authorization::{Session, Target},
        };
        let t = Target::new(Protocol::Claude, "https://fixture.invalid", "fixture").unwrap();
        let mut session = Session::default();
        session.enable(t.clone(), MARKER.into()).unwrap();
        view.update(cx, |s, _| s.assistant.active = Some((t, Arc::new(session))));
        let dir = std::env::temp_dir().join(format!("expenses-restore-ui-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        click(cx, "nav-4");
        click(cx, "data-panel");
        let choose = |path, cx: &mut VisualTestContext| {
            view.update(cx, |s, cx| s.selected_data(path, cx));
            cx.run_until_parked();
        };
        choose(dir.clone(), cx);
        let file = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-02".into(),
            category: "餐饮".into(),
            fen: 100,
            note: String::new(),
        };
        assert_eq!(
            w.request(Some(Change::Create("ui".into(), entry)))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
                .count,
            1
        );
        click(cx, "data-recent0");
        cx.run_until_parked();
        assert!(cx.debug_bounds("data-replace").is_some());
        cx.simulate_keystrokes("ctrl-s");
        cx.run_until_parked();
        assert!(cx.debug_bounds("data-cancel").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("data-open").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("data-panel").is_some());
        cx.simulate_keystrokes("ctrl-b");
        cx.run_until_parked();
        assert!(cx.debug_bounds("data-open").is_some());
        let original = dir.join("original.sqlite3");
        std::fs::rename(&file, &original).unwrap();
        w.snapshot(file.clone()).unwrap().recv().unwrap().unwrap();
        click(cx, "data-recent0");
        cx.run_until_parked();
        assert!(cx.debug_bounds("data-replace").is_none());
        view.read_with(cx, |s, _| {
            assert!(s.settings.message.contains("备份文件已变化"))
        });
        std::fs::remove_file(&file).unwrap();
        std::fs::rename(original, &file).unwrap();
        assert_eq!(w.request(None).unwrap().recv().unwrap().unwrap().count, 1);
        choose(file, cx);
        click(cx, "data-replace");
        view.read_with(cx, |s, _| {
            assert!(
                s.settings.message.contains("已恢复"),
                "{}",
                s.settings.message
            );
            assert!(s.overview.is_none() && s.rows.is_empty() && !s.busy)
        });
        assert_eq!(w.request(None).unwrap().recv().unwrap().unwrap().count, 0);
        let files = std::fs::read_dir(&dir)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(files.len(), 2);
        for file in files {
            let bytes = std::fs::read(file.path()).unwrap();
            assert!(bytes.starts_with(b"SQLite format 3\0"));
            check(&bytes);
        }
        std::fs::remove_dir_all(dir).unwrap();
    });
}
#[test]
fn escape_invalidates_connection_guard_and_cancels_restore() {
    with_window(|_, view, cx| {
        click(cx, "nav-4");
        click(cx, "prefs-models");
        let guard = view.update(cx, |s, cx| {
            cx.notify();
            s.settings.simulate_testing()
        });
        cx.run_until_parked();
        assert!(guard.upgrade().is_some());
        cx.simulate_keystrokes("escape");
        assert!(guard.upgrade().is_none());
        assert!(cx.debug_bounds("config-review").is_some());
        view.update(cx, |s, cx| {
            assert!(s.settings.message.contains("无法撤回"));
            s.settings.simulate_restore();
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("config-restore").is_some());
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("config-review").is_some());
        view.read_with(cx, |s, _| {
            assert_eq!(s.settings.message, "配置操作已取消");
            assert!(s.assistant.active.is_none());
        });
    });
}
#[test]
fn settings_require_target_and_delete_confirmation() {
    with_window(|_, view, cx| {
        click(cx, "nav-4");
        cx.simulate_keystrokes("f9");
        view.read_with(cx, |s, _| assert!(s.settings.message.contains("模型")));
        cx.simulate_keystrokes("f6 f7");
        cx.simulate_input("https://example.com");
        cx.simulate_keystrokes("f8");
        cx.simulate_input("qa-model");
        cx.simulate_keystrokes("f9");
        let msg = view.read_with(cx, |s, _| s.settings.message.clone());
        assert!(cx.debug_bounds("config-test").is_some(), "{msg}");
        cx.simulate_keystrokes("f9 ctrl-s escape");
        view.read_with(cx, |s, _| {
            assert!(s.settings.message.contains("未发送测试请求"))
        });
        assert!(cx.debug_bounds("config-review").is_some());
        click(cx, "config-remove");
        assert!(cx.debug_bounds("config-confirm").is_some());
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |s, _| assert_eq!(s.settings.message, "配置操作已取消"));
        assert!(cx.debug_bounds("config-review").is_some());
        assert!(cx.debug_bounds("config-confirm").is_none());
    });
}
#[test]
fn interpretation_requires_click_and_preserves_details() {
    use expenses_track::{
        ai::Protocol,
        authorization::{Session, Target},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    with_window(|worker, view, cx| {
        click(cx, "nav-2");
        worker
            .request(Some(Change::Create(
                "private-id".into(),
                Entry {
                    merchant: None,
                    occurred_time: None,
                    income: false,
                    fen: 1299,
                    category: "餐饮".into(),
                    day: "2026-01-10".into(),
                    note: "private-note".into(),
                },
            )))
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        view.update(cx, |s, cx| {
            s.assistant.simulate_answer(worker);
            cx.notify()
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("ai-interpret").is_none());
        view.update(cx, |s, cx| {
            let t = Target::new(Protocol::OpenAi, "https://example.invalid", "test").unwrap();
            let mut session = Session::default();
            session.enable(t.clone(), "test-only".into()).unwrap();
            s.assistant.active = Some((t, Arc::new(session)));
            s.assistant.mock_interpretation = Some(|prompt| {
                assert!(
                    prompt.contains("12.99")
                        && prompt.contains("餐饮")
                        && !prompt.contains("private-")
                        && !prompt.contains("test-only")
                );
                match CALLS.fetch_add(1, Ordering::SeqCst) {
                    0 => Err("offline"),
                    1 => Ok("1 金额999".into()),
                    _ => Ok("1".into()),
                }
            });
            cx.notify()
        });
        cx.run_until_parked();
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
        for (i, hint) in ["保留本地", "保留本地", "12.99"].into_iter().enumerate() {
            click(cx, "ai-interpret");
            assert_eq!(CALLS.load(Ordering::SeqCst), i + 1);
            view.read_with(cx, |s, _| {
                assert!(s.assistant.message.contains(hint) && !s.assistant.message.contains("999"))
            });
        }
        click(cx, "ai-details");
        view.read_with(cx, |s, _| {
            assert_eq!(s.page, Page::Ledger);
            assert_eq!(s.rows.len(), 1);
            assert_eq!(s.rows[0].fen, 1299)
        });
    });
}
#[test]
fn answer_revision_guards_details() {
    with_window(|worker, view, cx| {
        click(cx, "nav-2");
        view.update(cx, |s, cx| {
            s.assistant.simulate_answer(worker);
            cx.notify()
        });
        cx.run_until_parked();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            fen: 1299,
            category: "餐饮".into(),
            day: "2026-01-10".into(),
            note: String::new(),
        };
        worker
            .request(Some(Change::Create("after".into(), entry)))
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        cx.simulate_keystrokes("f5");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.keys.assistant_return.is_some());
            assert!(s.applied == Filter::default());
            assert!(s.assistant.message.contains("过期"))
        });
        cx.simulate_keystrokes("f5");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.assistant.message.contains("已在本地")));
        cx.simulate_keystrokes("f5");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert_eq!(s.page, Page::Ledger);
            assert_eq!(s.rows.len(), 1);
            assert_eq!(s.rows[0].fen, 1299);
            assert_eq!(s.filters.kind, 1)
        });
    });
}
#[test]
fn assistant_clarifies_and_rejects_late_drafts() {
    with_window(|worker, view, cx| {
        click(cx, "nav-2");
        let deliver = |source: &str, current: &str, reply: &str, cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                view.update(cx, |s, cx| {
                    s.assistant
                        .simulate_draft_reply(source, current, reply, w, cx);
                    cx.notify();
                })
            });
            cx.run_until_parked();
        };
        for (input, intent, hint) in [
            ("买午饭", "amount", "补充金额"),
            ("午饭20晚饭30", "multiple", "逐笔"),
            ("朋友50元", "kind", "收入还是支出"),
            ("那天买菜10元", "day", "明确日期"),
        ] {
            deliver(input, input, &format!(r#"{{"intent":"{intent}"}}"#), cx);
            view.read_with(cx, |s, _| assert!(s.assistant.message.contains(hint)));
            assert!(cx.debug_bounds("ai-suggestions").is_some());
        }
        let reply = r#"{"intent":"draft","amount":"20","kind":"支出","day":"today","category":"餐饮","note":"午饭"}"#;
        deliver("午饭20", "午饭25", reply, cx);
        view.read_with(cx, |s, _| {
            assert!(s.assistant.message.contains("输入已变更"));
            assert!(s.draft.is_none());
        });
        assert!(cx.debug_bounds("ai-suggestions").is_some());
        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.assistant.message.contains("输入已变更"));
            assert!(s.draft.is_none());
        });
        deliver("午饭20", "午饭20", reply, cx);
        cx.simulate_keystrokes("f3");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        assert!(cx.debug_bounds("ai-suggestions").is_none());
        click(cx, "ai-action");
        click(cx, "discard");
        click(cx, "confirm-discard");
        deliver("午饭20", "午饭20", reply, cx);
        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.draft.is_some()));
        click(cx, "discard");
        click(cx, "confirm-discard");
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
    });
}
#[test]
fn assistant_failure_keeps_input_for_manual_entry() {
    with_window(|worker, view, cx| {
        let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        click(cx, "nav-2");
        for error in ["授权失败", "限流", "损坏响应", "请求超时"] {
            cx.update(|w, cx| {
                view.update(cx, |s, cx| {
                    s.assistant.simulate_failure(error, w, cx);
                    cx.notify()
                })
            });
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert_eq!(s.assistant.message, error));
            cx.simulate_keystrokes("f3");
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(s.draft.as_ref().unwrap().assistant_manual)
            });
            click(cx, "discard");
            view.read_with(cx, |s, cx| {
                assert_eq!(s.assistant.message, error);
                assert_eq!(s.assistant.retained_input(cx), "午餐12.99")
            });
            assert!(rows().is_empty());
        }
        click(cx, "ai-manual");
        view.update(cx, |s, cx| {
            s.draft.as_mut().unwrap().set_test_date();
            cx.notify()
        });
        cx.run_until_parked();
        cx.simulate_input("12.99");
        click(cx, "review");
        assert!(rows().is_empty());
        click(cx, "done");
        let saved = rows();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].fen, 1299);
        view.read_with(cx, |s, cx| {
            assert_eq!(s.assistant.message, "手动记账已保存，请勿重复记账");
            assert_eq!(s.assistant.retained_input(cx), "午餐12.99");
        });
    });
}
#[test]
#[ignore = "模拟模型挂起时的虚拟窗口取消反馈计时"]
fn assistant_cancel_latency() {
    with_window(|worker, view, cx| {
        click(cx, "nav-2");
        let mut times = vec![];
        for i in 0..31 {
            let reply = view.update(cx, |s, cx| {
                cx.notify();
                s.assistant.pending_reply()
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds("ai-suggestions").is_none());
            let target = cx.debug_bounds("ai-action").unwrap().center();
            let start = std::time::Instant::now();
            cx.simulate_click(target, Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("ai-suggestions").is_some());
            let elapsed = start.elapsed();
            if i > 0 {
                times.push(elapsed)
            }
            view.update(cx, |s, cx| reply(&mut s.assistant, cx));
        }
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
        times.sort();
        println!("assistant cancel p95={:?} max={:?}", times[28], times[29]);
        assert!(times[29] <= std::time::Duration::from_secs(1));
    });
}
#[test]
fn assistant_requires_authorization() {
    with_window(|worker, view, cx| {
        click(cx, "nav-2");
        cx.simulate_keystrokes("ctrl-f");
        cx.run_until_parked();
        cx.simulate_input("午餐");
        let reply = view.update(cx, |s, cx| {
            assert_eq!(s.assistant.retained_input(cx), "午餐");
            cx.notify();
            s.assistant.pending_reply()
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("f4");
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            reply(&mut s.assistant, cx);
            assert_eq!(s.assistant.retained_input(cx), "午餐");
        });
        click(cx, "ai-action");
        view.update(cx, |s, cx| {
            assert!(s.assistant.message.contains("设置"));
            s.assistant.simulate_cancel(cx);
        });
        cx.simulate_keystrokes("ctrl-f");
        cx.run_until_parked();
        cx.simulate_input("花了多少？");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.assistant.message.contains("设置"));
        });
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
    });
}
#[test]
fn export_visible_then_reimport_skips_existing() {
    with_window(|w, view, cx| {
        let dir = std::env::temp_dir().join(format!("expenses-csv-ui-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-02".into(),
            category: "餐饮".into(),
            fen: 123,
            note: "测试,中文".into(),
        };
        w.request(Some(Change::Create("export-ui".into(), entry)))
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        click(cx, "nav-3");
        click(cx, "export-open");
        view.update(cx, |s, cx| {
            s.write_export(dir.clone(), Default::default(), cx)
        });
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(
                s.import_page.message.contains("已导出 1 笔"),
                "{}",
                s.import_page.message
            )
        });
        let file = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let rows = import_page::decode(&file).unwrap();
        let p = w.preview(rows).unwrap().recv().unwrap().unwrap();
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].status, expenses_track::storage::Status::Existing);
        assert_eq!(p.totals().count, 0);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    });
}
#[test]
fn export_keyboard_ranges_and_cancel() {
    with_window(|_, _, cx| {
        click(cx, "nav-3");
        for (key, save) in [
            ("ctrl-e", true),
            ("f8", false),
            ("ctrl-s", false),
            ("ctrl-t", true),
            ("f10", true),
            ("ctrl-t", true),
            ("ctrl-up", false),
            ("ctrl-down", true),
            ("ctrl-backspace", true),
            ("f9", true),
            ("ctrl-backspace", false),
            ("f7", true),
            ("f8", false),
            ("f6", true),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert!(cx.debug_bounds("export-back").is_some(), "{key}");
            assert_eq!(cx.debug_bounds("export-save").is_some(), save, "{key}");
        }
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("pick-import").is_some());
    });
}
#[test]
fn export_ranges_and_cancel() {
    with_window(|_, _, cx| {
        click(cx, "nav-3");
        click(cx, "export-open");
        assert!(cx.debug_bounds("export-save").is_some());
        click(cx, "export-dates");
        assert!(cx.debug_bounds("export-save").is_none());
        click(cx, "export-all");
        assert!(cx.debug_bounds("export-save").is_some());
        click(cx, "export-back");
        assert!(cx.debug_bounds("pick-import").is_some());
    });
}
#[test]
#[ignore = "虚拟文件选择等待阶段的取消反馈计时，非万行解析或实机"]
fn picker_cancel_feedback_latency() {
    with_window(|worker, view, cx| {
        click(cx, "nav-3");
        let mut samples = Vec::new();
        for i in 0..31 {
            click(cx, "pick-import");
            assert!(cx.did_prompt_for_paths());
            let target = cx.debug_bounds("cancel-preview").unwrap().center();
            let start = std::time::Instant::now();
            cx.simulate_click(target, Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("pick-import").is_some());
            assert!(cx.debug_bounds("cancel-preview").is_none());
            let elapsed = start.elapsed();
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.message, "已取消预览，未写入账本。")
            });
            if i > 0 {
                samples.push(elapsed)
            }
            cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert!(s.import_page.preview.is_none()));
        }
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
        samples.sort();
        println!("picker cancel p95={:?} max={:?}", samples[28], samples[29]);
        assert!(samples[29] <= std::time::Duration::from_secs(1));
    });
}
#[test]
#[ignore = "真实万行 CSV 解码并行虚拟窗口交互"]
fn cancel_during_decode() {
    with_window(|worker, view, cx| {
        let mut csv =
            String::from("账本流水-v1\n账户标识,交易号,日期,收支,金额（元）,分类,备注,状态\n");
        for i in 0..10000 {
            csv.push_str(&format!(
                "测试账户,{i:08},2026-01-02,支出,12.30,餐饮,早餐,成功\n"
            ));
        }
        click(cx, "nav-3");
        let token = view.update(cx, |s, cx| {
            cx.notify();
            s.import_page.start_test_preview()
        });
        cx.run_until_parked();
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        let parser = std::thread::spawn(move || {
            tx.send(()).unwrap();
            let (_, rows) = expenses_track::import::decode_statement(csv.as_bytes()).unwrap();
            (rows.len(), token.load(std::sync::atomic::Ordering::Acquire))
        });
        rx.recv().unwrap();
        click(cx, "toolbar-search");
        cx.simulate_input("早餐");
        click(cx, "action-0");
        view.read_with(cx, |s, _| assert_eq!(s.applied.keyword, "早餐"));
        click(cx, "nav-3");
        let target = cx.debug_bounds("cancel-preview").unwrap().center();
        assert!(!parser.is_finished());
        let start = std::time::Instant::now();
        cx.simulate_click(target, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("pick-import").is_some());
        let elapsed = start.elapsed();
        assert_eq!(parser.join().unwrap(), (10000, true));
        println!("decode cancel={elapsed:?}");
        assert!(elapsed <= std::time::Duration::from_secs(1));
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
    });
}
#[test]
fn pending_import_allows_filter_input_and_ignores_late_picker() {
    with_window(|worker, view, cx| {
        click(cx, "nav-3");
        click(cx, "pick-import");
        assert!(cx.did_prompt_for_paths());
        click(cx, "nav-1");
        click(cx, "keyword");
        cx.simulate_input("早餐");
        click(cx, "action-0");
        view.read_with(cx, |s, _| assert_eq!(s.applied.keyword, "早餐"));
        click(cx, "nav-3");
        click(cx, "cancel-preview");
        assert!(cx.debug_bounds("pick-import").is_some());
        cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.import_page.preview.is_none());
            assert_eq!(s.import_page.message, "已取消预览，未写入账本。");
        });
        click(cx, "pick-import");
        cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
        cx.run_until_parked();
        assert!(cx.debug_bounds("review-import").is_some());
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
    });
}
#[test]
fn replacement_preserves_choices_until_success() {
    with_window(|worker, view, cx| {
        click(cx, "nav-3");
        cx.simulate_keystrokes("ctrl-o");
        cx.run_until_parked();
        cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
        cx.run_until_parked();
        cx.simulate_keystrokes("f7 f9");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 2)
        });
        cx.simulate_keystrokes("f7 f10");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
        });
        cx.simulate_keystrokes("f9");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 2)
        });
        cx.simulate_keystrokes("f8 f8 f8 f10");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-o");
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_paths());
        cx.simulate_keystrokes("ctrl-o escape");
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_paths());
        view.read_with(cx, |s, _| {
            assert_eq!(
                s.import_page.preview.as_ref().unwrap().items[1].selected(),
                Some(false)
            )
        });
        assert!(cx.debug_bounds("keep-1").is_some());
        click(cx, "pick-import");
        click(cx, "replace-preview");
        assert!(cx.did_prompt_for_paths());
        assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx))));
        cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
        cx.run_until_parked();
        assert!(cx.debug_bounds("resume-preview").is_some());
        click(cx, "resume-preview");
        for path in [None, Some("missing-replacement.csv"), Some("ledger-v1.csv")] {
            view.read_with(cx, |s, _| {
                assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
            });
            click(cx, "pick-import");
            assert!(!cx.did_prompt_for_paths());
            click(cx, "replace-preview");
            assert!(cx.did_prompt_for_paths());
            cx.simulate_path_prompt_response(|_| path.map(|p| vec![p.into()]));
            cx.run_until_parked();
            if path == Some("missing-replacement.csv") {
                view.read_with(cx, |s, _| {
                    assert!(s.import_page.message.contains("仍显示原文件"))
                });
            }
            assert_eq!(
                worker.request(None).unwrap().recv().unwrap().unwrap().count,
                0
            );
        }
        view.read_with(cx, |s, _| {
            assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 2)
        });
    });
}
#[test]
fn import_selection_cancel_and_commit() {
    with_window(|worker, view, cx| {
        click(cx, "nav-3");
        assert!(cx.debug_bounds("pick-import").is_some());
        use expenses_track::storage::FilePreview;
        let preview = || {
            let (rows, format, digest) =
                import_page::read_statement(std::path::Path::new("ledger-v1.csv")).unwrap();
            worker
                .preview_file(rows, format, digest)
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
        };
        let FilePreview::New(p) = preview() else {
            panic!()
        };
        view.update(cx, |s, cx| {
            s.import_page.preview = Some(p);
            cx.notify()
        });
        for (width, height) in [(720., 720.), (1024., 550.), (1440., 900.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            let last = cx.debug_bounds("import-stat-3").unwrap();
            let action = cx.debug_bounds("skip-0").unwrap();
            let first = cx.debug_bounds("review-row-0").unwrap();
            let next = cx.debug_bounds("review-row-1").unwrap();
            assert_eq!(first.right(), next.right());
            let footer = cx.debug_bounds("review-footer").unwrap();
            assert!(
                footer.bottom() <= px(height)
                    && footer.top() >= first.bottom()
                    && footer.right() <= px(width),
                "{width} {footer:?} {first:?}"
            );
            assert!(
                (first.right() - last.right()).abs() <= px(1.),
                "{width} {first:?} {last:?}"
            );
            assert!(
                last.right() <= px(width)
                    && last.bottom() <= action.top()
                    && action.bottom() <= px(height),
                "{width} {last:?} {action:?}"
            );
        }
        click(cx, "request-discard-preview");
        click(cx, "resume-preview");
        assert!(cx.debug_bounds("review-footer").is_some());
        let (index, target) = view.read_with(cx, |s, _| {
            let current = s.import_page.preview.as_ref().unwrap().items[0]
                .editable_category()
                .unwrap();
            s.catalog
                .items
                .iter()
                .filter(|c| c.active && !c.income)
                .enumerate()
                .find(|(_, c)| c.name != current)
                .map(|(i, c)| (i, c.name.clone()))
                .unwrap()
        });
        click(cx, "review-category-0");
        popup_click(cx, "review-category-0", 40., 23. + 32. * index as f32);
        view.read_with(cx, |s, _| {
            let p = s.import_page.preview.as_ref().unwrap();
            assert_eq!(p.items[0].editable_category(), Some(target.as_str()));
            assert_eq!(
                p.batch().unwrap().rows[0].action.as_ref().unwrap().category,
                target
            );
            assert_eq!(p.totals().count, 2);
        });
        click(cx, "skip-0");
        click(cx, "skip-1");
        assert!(cx.debug_bounds("review-import").is_none());
        cx.simulate_keystrokes("ctrl-r ctrl-s");
        cx.run_until_parked();
        assert!(cx.debug_bounds("commit-import").is_none());
        click(cx, "keep-0");
        let close = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx)))
        };
        click(cx, "nav-4");
        click(cx, "data-panel");
        assert!(cx.debug_bounds("data-open").is_some());
        assert!(!close(cx));
        cx.run_until_parked();
        click(cx, "resume-preview");
        view.read_with(cx, |s, _| {
            assert_eq!(s.settings.message, "个人账本 · 人民币（CNY）")
        });
        view.read_with(cx, |s, _| {
            assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
        });
        assert!(!close(cx));
        cx.run_until_parked();
        click(cx, "discard-preview");
        assert!(close(cx));
        let FilePreview::New(p) = preview() else {
            panic!()
        };
        view.update(cx, |s, cx| {
            s.import_page.preview = Some(p);
            cx.notify()
        });
        cx.run_until_parked();
        click(cx, "skip-1");
        cx.simulate_keystrokes("ctrl-s ctrl-r ctrl-r");
        cx.run_until_parked();
        for (width, height) in [(720., 720.), (1024., 550.), (1440., 900.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            let card = cx.debug_bounds("confirm-card").unwrap();
            let button = cx.debug_bounds("commit-import").unwrap();
            assert!(
                card.top() >= px(0.)
                    && card.bottom() <= px(height)
                    && button.right() <= card.right()
                    && button.bottom() <= card.bottom(),
                "{width} {card:?} {button:?}"
            );
            assert!(cx.debug_bounds("review-footer").is_none());
        }
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("review-import").is_some());
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
        click(cx, "review-import");
        cx.simulate_keystrokes("ctrl-s ctrl-s");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.import_page.message.contains("已入账 1 笔"))
        });
        click(cx, "nav-1");
        for (source, count) in [(1, 0), (2, 1), (3, 0), (4, 0), (5, 1), (6, 0), (7, 0)] {
            view.update(cx, |s, cx| {
                s.filters.source = source;
                cx.notify()
            });
            click(cx, "action-0");
            view.read_with(cx, |s, _| {
                assert_eq!(s.applied.imported, Some(source >= 2));
                assert_eq!(s.rows.len(), count)
            });
        }
        click(cx, "action-1");
        view.read_with(cx, |s, _| assert_eq!(s.applied.imported, None));
        click(cx, "nav-3");
        let FilePreview::Previous {
            id,
            details,
            history,
        } = preview()
        else {
            panic!()
        };
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, id);
        assert_eq!(details.len(), 3);
        assert_eq!(details.iter().filter(|p| p.action.is_ok()).count(), 1);
        cx.simulate_keystrokes("ctrl-h");
        cx.run_until_parked();
        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
        assert!(cx.debug_bounds("batch-0").is_some());
        cx.simulate_keystrokes("f8 f2");
        cx.run_until_parked();
        assert!(cx.debug_bounds("history-back").is_some());
        for (width, height) in [(720., 720.), (1024., 550.), (1440., 900.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            let summary = cx.debug_bounds("batch-summary").unwrap();
            let link = cx.debug_bounds("batch-ledger").unwrap();
            assert!(
                link.bottom() <= summary.top()
                    && summary.right() <= px(width)
                    && summary.bottom() < px(height)
            );
        }
        for (key, index) in [
            ("ctrl-pagedown", 2),
            ("f8", 0),
            ("f7", 2),
            ("ctrl-pageup", 0),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert!(
                cx.debug_bounds(if index == 0 {
                    "detail-0-true"
                } else {
                    "detail-2-true"
                })
                .is_some()
            );
        }
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("batch-0").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.import_page.message.is_empty()));
        assert!(cx.debug_bounds("pick-import").is_some());
        click(cx, "nav-1");
        view.read_with(cx, |s, _| {
            assert_eq!(s.rows.len(), 1);
            assert_eq!(s.rows[0].fen, 1230);
        });
    });
}
#[test]
fn month_navigation_and_ledger_drilldown() {
    with_window(|worker, view, cx| {
        let (start, end) = worker
            .query(
                None,
                Filter {
                    month_offset: Some(0),
                    ..Default::default()
                },
            )
            .unwrap()
            .recv()
            .unwrap()
            .unwrap()
            .range
            .unwrap();
        for (id, income, fen, category) in [("out", false, 1299, "餐饮"), ("in", true, 800, "工资")]
        {
            let entry = Entry {
                merchant: None,
                occurred_time: None,
                income,
                fen,
                category: category.into(),
                day: start.clone(),
                note: "测试".into(),
            };
            worker
                .request(Some(Change::Create(id.into(), entry)))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
        }
        view.update(cx, |s, cx| s.request(None, cx));
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            let m = s.overview.as_ref().unwrap();
            assert_eq!((m.count, m.income, m.expense), (2, 800, 1299));
        });
        view.update(cx, |s, cx| {
            let m = s.overview.as_mut().unwrap();
            m.income = 2_500_002_345;
            m.expense = 99_999_999_999_999_999;
            cx.notify();
        });
        for width in [1024., 720., 772., 960., 1440.] {
            let height = if width == 1024. { 550. } else { 900. };
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            if width >= 960. {
                let bounds = cx.debug_bounds("sidebar-stats").unwrap();
                assert!(bounds.bottom() <= px(height) && bounds.right() <= px(theme::SIDEBAR));
            } else {
                assert!(cx.debug_bounds("sidebar-stats").is_none());
            }
            let bar = cx.debug_bounds("month-bar").unwrap();
            for key in ["month-0", "month-1", "month-2"] {
                let button = cx.debug_bounds(key).unwrap();
                assert!(
                    button.right() <= bar.right()
                        && button.bottom() <= bar.bottom()
                        && bar.bottom() <= cx.debug_bounds("metric-0").unwrap().top()
                );
            }
            for (metric, label) in [
                ("metric-0", "total-0"),
                ("metric-1", "total-1"),
                ("metric-2", "total-2"),
                ("metric-3", "total-3"),
            ] {
                let card = cx.debug_bounds(metric).unwrap();
                assert_eq!(card.size.height, px(140.));
                let total = cx.debug_bounds(label).unwrap();
                assert!(
                    card.bottom() <= px(height)
                        && card.right() <= px(width)
                        && total.right() <= card.right()
                        && total.bottom() <= card.bottom(),
                    "{width} {card:?} {total:?}"
                );
            }
        }
        for (key, offset, count) in [
            ("ctrl-pageup", -1, 0),
            ("ctrl-pagedown", 0, 2),
            ("ctrl-pagedown", 1, 0),
            ("ctrl-t", 0, 2),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(
                    (s.month, s.overview.as_ref().unwrap().count),
                    (offset, count)
                )
            });
        }
        click(cx, "month-0");
        view.read_with(cx, |s, _| {
            assert_eq!(s.month, -1);
            assert_eq!(s.overview.as_ref().unwrap().count, 0);
        });
        assert!(cx.debug_bounds("metric-1").is_none());
        cx.simulate_keystrokes("f7");
        view.read_with(cx, |s, _| assert_eq!(s.page, Page::Overview));
        click(cx, "month-1");
        for (key, kind, n) in [("f6", 2, 1), ("f7", 1, 1), ("f8", 0, 2)] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(s.page, Page::Ledger);
                assert_eq!((s.filters.kind, s.rows.len()), (kind, n));
                assert_eq!(s.applied.start.as_ref(), Some(&start));
                assert_eq!(s.applied.end.as_ref(), Some(&end));
            });
            cx.simulate_keystrokes("ctrl-1");
            cx.run_until_parked();
        }
        for (card, kind, income) in [("metric-2", 2, Some(true)), ("metric-0", 0, None)] {
            click(cx, card);
            view.read_with(cx, |s, _| {
                assert_eq!(s.page, Page::Ledger);
                assert_eq!(s.filters.kind, kind);
                assert_eq!(s.applied.income, income);
                assert_eq!(s.applied.start.as_ref(), Some(&start));
                assert_eq!(s.applied.end.as_ref(), Some(&end));
                assert!(s.rows.iter().any(|row| row.id == "in"));
                assert_eq!(s.rows.len(), if kind == 2 { 1 } else { 2 });
            });
            click(cx, "nav-0");
        }
        click(cx, "metric-1");
        view.read_with(cx, |s, _| {
            assert_eq!(s.page, Page::Ledger);
            assert_eq!(s.applied.start.as_ref(), Some(&start));
            assert_eq!(s.applied.end.as_ref(), Some(&end));
            assert_eq!(s.applied.income, Some(false));
            assert_eq!(s.rows.len(), 1);
            assert_eq!(s.rows[0].id, "out");
            assert!(!s.busy);
        });
    });
}
#[test]
fn calendar_range_and_empty_filters() {
    with_window(|worker, view, cx| {
        for (id, day, income) in [
            ("early", "2025-12-31", true),
            ("match", "2026-01-01", true),
            ("late", "2026-01-02", true),
            ("expense", "2026-01-01", false),
        ] {
            worker
                .request(Some(Change::Create(
                    id.into(),
                    Entry {
                        merchant: None,
                        occurred_time: None,
                        day: day.into(),
                        income,
                        fen: 100,
                        category: "其他".into(),
                        note: String::new(),
                    },
                )))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
        }
        click(cx, "nav-1");
        view.update(cx, |s, cx| {
            s.filters.months = [Some((2026, 1)), Some((2026, 1))];
            cx.notify()
        });
        cx.run_until_parked();
        click(cx, "date-0");
        click(cx, "from-day-51");
        view.read_with(cx, |s, _| assert_eq!(s.filters.months[0], Some((2025, 12))));
        click(cx, "from-day-52");
        view.read_with(cx, |s, _| assert_eq!(s.filters.months[0], Some((2026, 1))));
        for (id, day) in [("date-0", "from-day-2"), ("date-1", "until-day-1")] {
            if id == "date-1" {
                click(cx, id);
            }
            click(cx, day);
        }
        view.read_with(cx, |s, _| {
            assert_eq!(s.filters.dates, [Some((2026, 1, 2)), Some((2026, 1, 1))])
        });
        click(cx, "action-0");
        view.read_with(cx, |s, _| {
            assert_eq!(s.status, "开始日期不能晚于结束日期");
            assert_eq!(s.rows.len(), 4);
            assert!(s.applied.start.is_none());
        });
        click(cx, "date-0");
        click(cx, "from-day-1");
        click(cx, "select-2");
        popup_click(cx, "select-2", 50., 87.);
        click(cx, "action-0");
        view.read_with(cx, |s, _| {
            assert_eq!(s.applied.income, Some(true));
            assert_eq!(s.rows.len(), 1);
            assert_eq!(s.rows[0].id, "match");
        });
        click(cx, "select-3");
        popup_click(cx, "select-3", 50., 55.);
        click(cx, "action-0");
        for id in ["action-2", "action-3"] {
            click(cx, id);
            view.read_with(cx, |s, _| {
                assert_eq!(s.applied.category.as_deref(), Some("餐饮"));
                assert!(s.rows.is_empty());
                assert_eq!((s.applied.page, s.pages), (0, 1));
            });
        }
    });
}
// Widget popups have no debug selectors. Offsets are logical pixels from the trigger's bottom left.
fn popup_click(cx: &mut VisualTestContext, id: &'static str, x: f32, y: f32) {
    let b = cx.debug_bounds(id).unwrap();
    cx.simulate_click(
        point(b.left() + px(x), b.bottom() + px(y)),
        Modifiers::default(),
    );
    cx.run_until_parked();
}
#[test]
fn ledger_exact_kind_popup_and_reset() {
    use expenses_track::storage::{Entry, Special};
    with_window(|worker, view, cx| {
        for (id, event) in [
            ("purchase", None),
            ("refund", Some(Special::Refund(Some("purchase".into())))),
            ("transfer", Some(Special::Transfer)),
            ("salary", None),
        ] {
            let income = id == "salary";
            let e = Entry {
                day: "2026-01-02".into(),
                merchant: None,
                occurred_time: None,
                note: String::new(),
                income,
                category: if income { "工资" } else { "餐饮" }.into(),
                fen: if id == "purchase" { 100 } else { 30 },
            };
            let change = match event {
                Some(kind) => Change::CreateSpecial(id.into(), e, kind),
                None => Change::Create(id.into(), e),
            };
            worker
                .request(Some(change))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
        }
        click(cx, "nav-1");
        for (index, expected) in [
            (3, vec!["purchase"]),
            (4, vec!["refund"]),
            (5, vec!["transfer"]),
            (1, vec!["purchase", "refund"]),
            (2, vec!["salary"]),
        ] {
            click(cx, "select-2");
            popup_click(cx, "select-2", 50., 23. + 32. * index as f32);
            click(cx, "action-0");
            view.read_with(cx, |s, _| {
                assert_eq!(s.filters.kind, index);
                let mut ids: Vec<_> = s.rows.iter().map(|r| r.id.as_str()).collect();
                ids.sort();
                assert_eq!(ids, expected);
            });
        }
        click(cx, "action-1");
        view.read_with(cx, |s, _| {
            assert_eq!(s.rows.len(), 4);
            assert_eq!(s.filters.kind, 0);
            assert!(s.applied.exact_kind.is_none());
        });
    });
}
#[test]
fn bulk_cross_page() {
    with_window(|worker, view, cx| {
        for i in 0..31 {
            let e = Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                fen: 100,
                day: "2026-01-02".into(),
                category: "餐饮".into(),
                note: String::new(),
            };
            worker
                .request(Some(Change::Create(format!("b{i}"), e)))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
        }
        click(cx, "nav-1");
        click(cx, "pick-0");
        cx.simulate_keystrokes("ctrl-pagedown");
        cx.run_until_parked();
        click(cx, "pick-0");
        click(cx, "bulk-category");
        click(cx, "bulk-cat-交通");
        let read = || worker.request(None).unwrap().recv().unwrap().unwrap();
        assert_eq!(read().category_counts["交通"], 2);
        cx.simulate_keystrokes("ctrl-a");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.bulk.summary().contains("31 笔 · 金额合计 ¥31.00"))
        });
        click(cx, "bulk-delete");
        assert_eq!(read().count, 31);
        click(cx, "bulk-cancel");
        assert_eq!(read().count, 31);
        click(cx, "bulk-delete");
        click(cx, "bulk-confirm");
        assert_eq!(read().count, 0);
        view.read_with(cx, |s, _| assert!(s.rows.is_empty()));
        click(cx, "trash-open");
        click(cx, "trash-row-0");
        click(cx, "trash-next");
        click(cx, "trash-row-0");
        click(cx, "trash-restore");
        assert_eq!(read().count, 2);
        click(cx, "trash-all");
        click(cx, "trash-restore");
        assert_eq!(read().count, 31);
        click(cx, "trash-close");
        click(cx, "bulk-all");
        click(cx, "bulk-delete");
        click(cx, "bulk-confirm");
        click(cx, "trash-open");
        click(cx, "trash-row-0");
        click(cx, "trash-purge");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(read().deleted.len(), 31);
        click(cx, "trash-purge");
        click(cx, "trash-confirm");
        assert_eq!(read().deleted.len(), 30);
        click(cx, "trash-empty");
        click(cx, "trash-cancel");
        assert_eq!(read().deleted.len(), 30);
        click(cx, "trash-empty");
        click(cx, "trash-confirm");
        assert!(read().deleted.is_empty());
    });
}
#[test]
fn detail_series_keeps_refunds_and_calendar_gaps() {
    let mut stats = SidebarStats::default();
    for (day, amount) in [
        ("2026-01-31", 300),
        ("2026-02-02", 400),
        ("2026-02-04", -100),
    ] {
        stats.net_days.insert(day.to_owned(), amount);
    }
    assert_eq!(
        stats.month_series("2026-02-04"),
        Some((2, 4, vec![400, 0, -100]))
    );
    assert_eq!(stats.month_series("2026-01-31"), Some((31, 31, vec![300])));
    assert_eq!(stats.month_series("2026-03-01"), None);
}
#[test]
fn ledger_filters_and_last_page_delete() {
    with_window(|worker, view, cx| {
        for i in 0..31 {
            let e = Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                fen: 100 + i,
                day: if i == 0 { "2026-01-01" } else { "2026-01-02" }.into(),
                category: if i == 1 { "交通" } else { "餐饮" }.into(),
                note: if i < 3 { "早餐" } else { "晚饭" }.into(),
            };
            worker
                .request(Some(Change::Create(format!("row-{i:02}"), e)))
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
        }
        click(cx, "nav-1");
        view.read_with(cx, |s, _| assert_eq!((s.pages, s.rows.len()), (2, 30)));
        assert!(cx.debug_bounds("ledger-day-0").is_some());
        assert!(cx.debug_bounds("ledger-day-1").is_none());
        view.read_with(cx, |s, _| {
            assert_eq!(s.ledger_stats.days["2026-01-02"], (0, 3465))
        });
        for (keys, page, count) in [
            ("ctrl-pageup f8 ctrl-pagedown", 1, 1),
            ("ctrl-pagedown", 1, 1),
            ("ctrl-pageup", 0, 30),
        ] {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(
                    (s.applied.page, s.rows.len(), s.selected_row),
                    (page, count, None)
                )
            });
        }
        for width in [1440., 1180., 1024., 772., 720., 1100.] {
            let height = if width == 1024. { 550. } else { 900. };
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            let nav = cx.debug_bounds("nav-3").unwrap();
            assert_eq!(cx.debug_bounds("ledger-summary").is_some(), width >= 1180.);
            view.read_with(cx, |s, _| assert_eq!(s.ledger_stats.count, 31));
            let title = cx.debug_bounds("nav-title-3").unwrap();
            assert!(title.left() >= nav.left() && title.right() <= nav.right());
            assert!(cx.debug_bounds("tip-Ctrl+4").is_none());
            let source = cx.debug_bounds("row-source-0").unwrap();
            let amount = cx.debug_bounds("row-amount-0").unwrap();
            assert!(
                source.size.width > px(0.)
                    && source.right() <= amount.left()
                    && amount.right() <= cx.debug_bounds("edit-0").unwrap().left(),
                "{width} {source:?} {amount:?}"
            );
            for id in ["action-3", "delete-0"] {
                let b = cx.debug_bounds(id).unwrap();
                assert!(
                    b.right() <= px(width) && b.bottom() <= px(height),
                    "{id} at {width}: {b:?}"
                );
            }
        }
        click(cx, "ledger-line-1");
        view.read_with(cx, |s, _| assert_eq!(s.selected_row, Some(1)));
        let first = cx.debug_bounds("edit-0").unwrap();
        let toolbar = cx.debug_bounds("action-0").unwrap();
        for dy in [-2400., 2400.] {
            cx.simulate_event(gpui::ScrollEvent {
                position: first.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            });
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("action-0").unwrap(), toolbar);
            if dy < 0. {
                let last = cx.debug_bounds("edit-29").unwrap();
                click(cx, "nav-0");
                click(cx, "nav-1");
                assert_eq!(cx.debug_bounds("edit-29"), Some(last));
                click(cx, "action-0");
                assert_eq!(cx.debug_bounds("edit-29"), Some(last));
                cx.simulate_keystrokes("ctrl-f");
                cx.run_until_parked();
                cx.simulate_input("晚饭");
                cx.simulate_keystrokes("f3");
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert_eq!((s.rows.len(), s.applied.page), (28, 0))
                });
                assert_eq!(cx.debug_bounds("edit-0").unwrap().top(), first.top());
                cx.simulate_keystrokes("ctrl-f3");
                cx.run_until_parked();
                view.read_with(cx, |s, _| {
                    assert!(s.applied == Filter::default());
                    assert_eq!((s.rows.len(), s.pages), (30, 2));
                });
                assert!(
                    last.bottom() <= px(900.) && last.center().y > first.center().y,
                    "{last:?}"
                );
            } else {
                assert_eq!(cx.debug_bounds("edit-0").unwrap(), first);
            }
        }
        click(cx, "date-0");
        view.read_with(cx, |s, _| assert_eq!(s.filters.menu, Some(0)));
        click(cx, "date-0");
        click(cx, "select-3");
        view.read_with(cx, |s, _| assert_eq!(s.filters.menu, Some(3)));
        let bounds = cx.debug_bounds("select-3").unwrap();
        cx.simulate_click(
            point(bounds.center().x, bounds.bottom() + px(55.)),
            Modifiers::default(),
        );
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert_eq!(s.filters.category, 1));
        click(cx, "keyword");
        cx.simulate_input("早餐");
        click(cx, "action-0");
        view.read_with(cx, |s, _| {
            assert_eq!(s.applied.keyword, "早餐");
            assert_eq!(s.rows.len(), 2);
        });
        click(cx, "action-1");
        click(cx, "action-3");
        view.read_with(cx, |s, _| {
            assert_eq!(s.applied.page, 1);
            assert_eq!(s.rows.len(), 1);
            assert_eq!(s.rows[0].id, "row-00");
        });
        click(cx, "nav-3");
        click(cx, "pick-import");
        cx.simulate_path_prompt_response(|_| Some(vec!["ledger-v1.csv".into()]));
        cx.run_until_parked();
        click(cx, "skip-1");
        click(cx, "nav-1");
        click(cx, "delete-0");
        assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx))));
        cx.run_until_parked();
        click(cx, "resume-preview");
        view.read_with(cx, |s, _| {
            assert!(s.draft.is_none());
            assert_eq!(s.import_page.preview.as_ref().unwrap().totals().count, 1)
        });
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            31
        );
        click(cx, "nav-1");
        click(cx, "delete-0");
        click(cx, "done");
        view.read_with(cx, |s, _| {
            assert_eq!((s.applied.page, s.pages, s.rows.len()), (0, 1, 30))
        });
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            30
        );
    });
}
#[test]
fn ai_wrong_amount_edit_and_double_confirmation() {
    with_window(|worker, view, cx| {
        let wrong=expenses_track::draft::parse(r#"{"intent":"draft","amount":"355.00","kind":"支出","day":"2026-12-12","category":"餐饮","note":"午餐"}"#,"2026-12-13").unwrap();
        assert!(cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&wrong, w, cx))));
        cx.run_until_parked();
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("35.50");
        assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&wrong, w, cx))));
        click(cx, "review");
        let point = cx.debug_bounds("done").unwrap().center();
        let read = || worker.request(None).unwrap().recv().unwrap().unwrap();
        assert_eq!(read().count, 0);
        cx.simulate_click(point, Modifiers::default());
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        let saved = read();
        assert_eq!(saved.count, 1);
        assert_eq!(saved.rows[0].fen, 3550);
        assert_eq!(saved.rows[0].note, "午餐");
        view.read_with(cx, |s, _| {
            assert_eq!(s.assistant.message, "AI 草稿已保存，请勿重复记账")
        });
    });
}
#[test]
fn ai_prefill_requires_confirmation() {
    with_window(|worker, view, cx| {
        let mut e=expenses_track::draft::parse(r#"{"intent":"draft","amount":"35.50","kind":"支出","day":"2026-12-12","category":"餐饮","note":"麦当劳"}"#,"2026-12-13").unwrap();
        let open = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&e, w, cx)))
        };
        assert!(open(cx));
        cx.run_until_parked();
        click(cx, "discard");
        click(cx, "confirm-discard");
        view.read_with(cx, |s, _| {
            assert_eq!(s.assistant.message, "已放弃 AI 草稿，未入账")
        });
        assert!(open(cx));
        cx.run_until_parked();
        e.fen = 999;
        assert!(!cx.update(|w, cx| view.update(cx, |s, cx| s.open_ai_draft(&e, w, cx))));
        click(cx, "review");
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            0
        );
        click(cx, "done");
        click(cx, "nav-1");
        view.read_with(cx, |s, _| {
            assert_eq!(s.rows.len(), 1);
            let r = &s.rows[0];
            assert_eq!(r.fen, 3550);
            assert_eq!(r.note, "麦当劳");
            assert_eq!(r.category, "餐饮");
            assert_eq!(r.day, "2026-12-12");
        });
    });
}
#[test]
fn keyboard_pages_respect_open_draft() {
    with_window(|_, view, cx| {
        for i in [1, 2, 3, 4, 5, 0] {
            cx.simulate_keystrokes(&format!("ctrl-{}", i + 1));
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert_eq!(s.keys.assistant_return.is_some(), i == 2);
                assert_eq!(s.page, if i == 2 { Page::Ledger } else { Page::ALL[i] })
            });
        }
        cx.simulate_keystrokes("ctrl-n");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-2");
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(s.page == Page::Overview && s.draft.is_some())
        });
    });
}
#[test]
fn keyboard_delete_requires_distinct_confirmation() {
    with_window(|worker, view, cx| {
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        cx.simulate_keystrokes("ctrl-n");
        cx.run_until_parked();
        cx.simulate_input("12");
        cx.simulate_keystrokes("ctrl-t ctrl-r");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-s");
        cx.run_until_parked();
        let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        cx.simulate_keystrokes("ctrl-d f8 ctrl-shift-d");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        cx.simulate_keystrokes("ctrl-d");
        cx.run_until_parked();
        assert!(cx.debug_bounds("done").is_some());
        cx.simulate_keystrokes("ctrl-d ctrl-s enter escape");
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        assert_eq!(rows().len(), 1);
        cx.simulate_keystrokes("ctrl-d");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-d");
        cx.run_until_parked();
        assert!(rows().is_empty());
    });
}
#[test]
fn keyboard_edit_income() {
    with_window(|worker, view, cx| {
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        cx.simulate_keystrokes("ctrl-n");
        cx.run_until_parked();
        cx.simulate_input("15");
        cx.simulate_keystrokes("f6 ctrl-t ctrl-r");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-s");
        cx.run_until_parked();
        let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        let before = rows();
        cx.simulate_keystrokes("f2");
        view.read_with(cx, |s, _| assert!(s.draft.is_none()));
        cx.simulate_keystrokes("f8 f2");
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        cx.simulate_input("工资补记");
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-s");
        cx.run_until_parked();
        let after = rows();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, before[0].id);
        assert!(after[0].income);
        assert_eq!(after[0].note, "工资补记");
    });
}
#[test]
fn keyboard_linked_refund() {
    with_window(|worker, view, cx| {
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        click(cx, "nav-1");
        let before = crate::calendar::local_day().unwrap();
        for amount in ["10", "20"] {
            cx.simulate_keystrokes("ctrl-n");
            cx.run_until_parked();
            cx.simulate_input(amount);
            cx.simulate_keystrokes("ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
        }
        let parent = view.read_with(cx, |s, _| s.rows[1].clone());
        cx.simulate_keystrokes("f9 f9 ctrl-f9");
        cx.run_until_parked();
        cx.simulate_input("3");
        cx.simulate_keystrokes("f6 f8 ctrl-r");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-s");
        cx.run_until_parked();
        let rows = worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        assert_eq!(rows.len(), 3);
        let refund = rows.iter().find(|r| r.special.is_some()).unwrap();
        let after = crate::calendar::local_day().unwrap();
        let days = [before, after].map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"));
        assert!(rows.iter().all(|r| days.contains(&r.day)));
        assert_eq!(refund.category, parent.category);
        assert_eq!(
            refund.special,
            Some(expenses_track::storage::Special::Refund(Some(parent.id)))
        );
    });
}
#[test]
fn keyboard_direction_saves_selected_type() {
    use expenses_track::storage::Special;
    for (keys, income, special) in [
        ("f6", true, None),
        ("f6 f6", false, Some(Special::Refund(None))),
        ("f6 f6 f6", false, Some(Special::Transfer)),
        ("f6 f6 f6 f6", false, None),
    ] {
        with_window(|worker, _, cx| {
            cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
            cx.simulate_keystrokes("ctrl-n");
            cx.run_until_parked();
            cx.simulate_input("27");
            cx.simulate_keystrokes("ctrl-t");
            cx.simulate_keystrokes(keys);
            cx.simulate_keystrokes("ctrl-r");
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            let rows = worker.request(None).unwrap().recv().unwrap().unwrap().rows;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].special, special);
            assert_eq!(rows[0].income, income);
        });
    }
}
#[test]
fn entry_tab_and_shift_tab_preserve_both_inputs() {
    with_window(|worker, view, cx| {
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        cx.simulate_keystrokes("ctrl-n");
        cx.run_until_parked();
        let expected = cx.update(|_, cx| view.read(cx).draft.as_ref().unwrap().test_category(1));
        cx.simulate_keystrokes("ctrl-t ctrl-up ctrl-down f7 f8 f8");
        cx.run_until_parked();
        cx.simulate_input("12");
        cx.simulate_keystrokes("ctrl-n");
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        cx.update(|w, cx| {
            assert!(
                view.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .field_focused(w, cx, true)
            )
        });
        cx.simulate_input("早餐");
        cx.simulate_keystrokes("shift-tab");
        cx.run_until_parked();
        cx.update(|w, cx| {
            assert!(
                view.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .field_focused(w, cx, false)
            )
        });
        cx.simulate_input(".99");
        for value in ["", "面馆", "09:05:01"] {
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            if !value.is_empty() {
                cx.simulate_input(value);
            }
        }
        cx.simulate_keystrokes("ctrl-s ctrl-r");
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("confirm-discard").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|w, cx| {
            assert!(
                view.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .field_focused(w, cx, false)
            )
        });
        cx.simulate_keystrokes("ctrl-s ctrl-r");
        cx.run_until_parked();
        let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        assert!(rows().is_empty());
        cx.simulate_keystrokes("ctrl-s ctrl-s");
        cx.run_until_parked();
        let saved = rows();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].fen, 1299);
        assert_eq!(saved[0].note, "早餐");
        assert_eq!(saved[0].merchant.as_deref(), Some("面馆"));
        assert_eq!(saved[0].occurred_time.as_deref(), Some("09:05:01"));
        assert_eq!(saved[0].category, expected);
        click(cx, "new-entry");
        for (key, note) in [("tab", true), ("shift-tab", false)] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            cx.update(|w, cx| {
                assert!(
                    view.read(cx)
                        .draft
                        .as_ref()
                        .unwrap()
                        .field_focused(w, cx, note)
                )
            });
        }
        click(cx, "discard");
        assert_eq!(rows().len(), 1);
    });
}
#[test]
fn escape_keeps_unsaved_entry_editable() {
    with_window(|worker, view, cx| {
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        click(cx, "new-entry");
        view.update(cx, |s, cx| {
            s.draft.as_mut().unwrap().set_test_date();
            cx.notify()
        });
        cx.run_until_parked();
        cx.simulate_input("12");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("confirm-discard").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(
            worker
                .request(None)
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
                .rows
                .is_empty()
        );
        cx.simulate_input(".99");
        click(cx, "review");
        click(cx, "done");
        let rows = worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fen, 1299);
    });
}
#[test]
fn edit_and_clear_transaction_details() {
    with_window(|worker, view, cx| {
        cx.update(|_, cx| gpui_widgets::text_input::bind_keys(cx));
        cx.simulate_resize(gpui::size(px(720.), px(720.)));
        cx.run_until_parked();
        let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        click(cx, "new-entry");
        for (width, height) in [(1024., 550.), (720., 720.)] {
            cx.simulate_resize(gpui::size(px(width), px(height)));
            cx.run_until_parked();
            for id in ["review", "discard"] {
                let b = cx.debug_bounds(id).unwrap();
                assert!(
                    b.right() <= px(width) && b.bottom() <= px(height),
                    "{id}: {b:?}"
                );
            }
        }
        view.update(cx, |s, cx| {
            s.draft.as_mut().unwrap().set_test_date();
            cx.notify()
        });
        cx.run_until_parked();
        cx.simulate_input("16");
        for (merchant, time) in [("面馆", "12:00:00"), ("茶馆", "09:01:02"), ("", "")] {
            let previous = rows();
            if !previous.is_empty() {
                click(cx, "edit-0");
            }
            for value in [None, Some(merchant), Some(time)] {
                cx.simulate_keystrokes("tab");
                cx.run_until_parked();
                if let Some(v) = value {
                    cx.simulate_keystrokes("ctrl-a backspace");
                    cx.run_until_parked();
                    if !v.is_empty() {
                        cx.simulate_input(v);
                    }
                }
            }
            click(cx, "review");
            assert_eq!(rows(), previous);
            click(cx, "done");
            let saved = rows();
            assert_eq!(saved.len(), 1);
            assert_eq!(
                saved[0].merchant.as_deref(),
                (!merchant.is_empty()).then_some(merchant)
            );
            assert_eq!(
                saved[0].occurred_time.as_deref(),
                (!time.is_empty()).then_some(time)
            );
            if let Some(before) = previous.first() {
                assert_eq!(saved[0].id, before.id);
                assert_eq!(saved[0].version, before.version + 1);
            }
        }
    });
}
#[test]
fn close_request_preserves_editable_entry() {
    with_window(|_, view, cx| {
        let close = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| view.update(cx, |s, cx| s.allow_close(w, cx)))
        };
        click(cx, "new-entry");
        view.update(cx, |s, cx| {
            s.draft.as_mut().unwrap().set_test_date();
            cx.notify()
        });
        cx.run_until_parked();
        cx.simulate_input("12");
        assert!(!close(cx));
        cx.run_until_parked();
        click(cx, "review");
        assert!(cx.debug_bounds("done").is_some());
        assert!(!close(cx));
        cx.run_until_parked();
        click(cx, "discard");
        click(cx, "confirm-discard");
        assert!(close(cx));
    });
}
#[test]
fn entry_validation_create_edit_and_delete() {
    with_window(|worker, view, cx| {
        let rows = || worker.request(None).unwrap().recv().unwrap().unwrap().rows;
        click(cx, "new-entry");
        view.update(cx, |s, cx| {
            s.draft.as_mut().unwrap().set_test_date();
            cx.notify()
        });
        cx.run_until_parked();
        cx.simulate_input("0");
        click(cx, "review");
        assert!(cx.debug_bounds("done").is_none());
        assert!(rows().is_empty());
        click(cx, "discard");
        click(cx, "confirm-discard");
        click(cx, "new-entry");
        view.update(cx, |s, cx| {
            s.draft.as_mut().unwrap().set_test_date();
            cx.notify()
        });
        cx.run_until_parked();
        cx.simulate_input("12.99");
        click(cx, "review");
        assert!(rows().is_empty());
        click(cx, "done");
        let saved = rows();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].fen, 1299);
        assert_eq!(saved[0].day, "2026-01-02");
        click(cx, "edit-0");
        click(cx, "in");
        click(cx, "review");
        click(cx, "done");
        let edited = rows();
        assert_eq!(edited.len(), 1);
        assert_eq!(edited[0].id, saved[0].id);
        assert!(edited[0].income);
        assert_eq!(edited[0].fen, 1299);
        click(cx, "delete-0");
        for (busy, uncertain) in [(true, false), (false, true), (false, false)] {
            view.update(cx, |s, cx| {
                s.busy = busy;
                s.uncertain = uncertain;
                cx.notify()
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            view.read_with(cx, |s, _| assert_eq!(s.draft.is_some(), busy || uncertain));
            let unchanged = rows();
            assert_eq!(unchanged.len(), 1);
            assert_eq!(unchanged[0].id, edited[0].id);
            assert_eq!(unchanged[0].version, edited[0].version);
        }
        click(cx, "delete-0");
        click(cx, "back");
        assert_eq!(rows().len(), 1);
        click(cx, "delete-0");
        click(cx, "done");
        assert!(rows().is_empty());
        view.read_with(cx, |s, _| assert!(s.rows.is_empty() && s.draft.is_none()));
    });
}
