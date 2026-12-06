// Home - a mirror of HomeService: YT Music filter chips, shelves ({key, title, kind, strapline, headerCover, ...}),
// and infinite-scroll continuations.
use std::pin::Pin;
use std::sync::Arc;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use yt_services::HomeSnapshot;

use super::{forward_watch, to_qlist};
use crate::context::ctx;
use crate::qt::QVariantList;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qlist.h");
        type QList_QVariant = cxx_qt_lib::QList<cxx_qt_lib::QVariant>;
    }

    unsafe extern "RustQt" {
        #[qobject]
        #[qproperty(QList_QVariant, shelves, READ, NOTIFY = shelves_changed)]
        #[qproperty(QList_QVariant, chips, READ, NOTIFY = chips_changed)]
        #[qproperty(QString, active_chip, cxx_name = "activeChip", READ, NOTIFY = active_chip_changed)]
        #[qproperty(bool, loading, READ, NOTIFY = loading_changed)]
        #[qproperty(bool, loading_more, cxx_name = "loadingMore", READ, NOTIFY = loading_more_changed)]
        #[qproperty(bool, has_more, cxx_name = "hasMore", READ, NOTIFY = has_more_changed)]
        #[qproperty(QString, error_text, cxx_name = "errorText", READ, NOTIFY = error_text_changed)]
        type Home = super::HomeRust;

        #[qsignal]
        #[cxx_name = "shelvesChanged"]
        fn shelves_changed(self: Pin<&mut Home>);
        #[qsignal]
        #[cxx_name = "chipsChanged"]
        fn chips_changed(self: Pin<&mut Home>);
        #[qsignal]
        #[cxx_name = "activeChipChanged"]
        fn active_chip_changed(self: Pin<&mut Home>);
        #[qsignal]
        #[cxx_name = "loadingChanged"]
        fn loading_changed(self: Pin<&mut Home>);
        #[qsignal]
        #[cxx_name = "loadingMoreChanged"]
        fn loading_more_changed(self: Pin<&mut Home>);
        #[qsignal]
        #[cxx_name = "hasMoreChanged"]
        fn has_more_changed(self: Pin<&mut Home>);
        #[qsignal]
        #[cxx_name = "errorTextChanged"]
        fn error_text_changed(self: Pin<&mut Home>);

        #[qinvokable]
        fn refresh(self: &Home, force: bool);
        #[qinvokable]
        #[cxx_name = "selectChip"]
        fn select_chip(self: &Home, key: &QString);
        #[qinvokable]
        #[cxx_name = "loadMore"]
        fn load_more(self: &Home);
    }

    impl cxx_qt::Threading for Home {}
    impl cxx_qt::Initialize for Home {}
}

#[derive(Default)]
pub struct HomeRust {
    snapshot: HomeSnapshot,
    shelves: QVariantList,
    chips: QVariantList,
    active_chip: QString,
    loading: bool,
    loading_more: bool,
    has_more: bool,
    error_text: QString,
}

impl qobject::Home {
    fn refresh(&self, force: bool) {
        ctx().services.home.refresh(force);
    }

    fn select_chip(&self, key: &QString) {
        ctx().services.home.select_chip(&key.to_string());
    }

    fn load_more(&self) {
        ctx().services.home.load_more();
    }

    fn apply(mut self: Pin<&mut Self>, next: HomeSnapshot) {
        let prev = std::mem::replace(&mut self.as_mut().rust_mut().snapshot, next.clone());
        if prev == next {
            return;
        }
        let shelves = !Arc::ptr_eq(&prev.shelves, &next.shelves) && prev.shelves != next.shelves;
        let chips = !Arc::ptr_eq(&prev.chips, &next.chips) && prev.chips != next.chips;
        let active_chip = prev.active_chip != next.active_chip;
        let loading = prev.loading != next.loading;
        let loading_more = prev.loading_more != next.loading_more;
        let has_more = prev.has_more != next.has_more;
        let error = prev.error_text != next.error_text;
        let mut this = self.as_mut().rust_mut();
        if shelves {
            let prev_len = prev.shelves.len();
            if prev_len > 0
                && prev_len < next.shelves.len()
                && this.shelves.len() as usize == prev_len
                && next.shelves[..prev_len] == prev.shelves[..]
            {
                let tail = to_qlist(&next.shelves[prev_len..]);
                for item in tail.iter() {
                    this.shelves.append(item.clone());
                }
            } else {
                this.shelves = to_qlist(&next.shelves);
            }
        }
        if chips {
            this.chips = to_qlist(&next.chips);
        }
        if active_chip {
            this.active_chip = QString::from(next.active_chip.as_str());
        }
        this.loading = next.loading;
        this.loading_more = next.loading_more;
        this.has_more = next.has_more;
        if error {
            this.error_text = QString::from(next.error_text.as_str());
        }
        if shelves {
            self.as_mut().shelves_changed();
        }
        if chips {
            self.as_mut().chips_changed();
        }
        if active_chip {
            self.as_mut().active_chip_changed();
        }
        if loading {
            self.as_mut().loading_changed();
        }
        if loading_more {
            self.as_mut().loading_more_changed();
        }
        if has_more {
            self.as_mut().has_more_changed();
        }
        if error {
            self.as_mut().error_text_changed();
        }
    }
}

impl cxx_qt::Initialize for qobject::Home {
    fn initialize(mut self: Pin<&mut Self>) {
        let mut watch = ctx().services.home.watch();
        let snapshot = watch.borrow_and_update().clone();
        self.as_mut().apply(snapshot);
        forward_watch(self.qt_thread(), watch, Self::apply);
    }
}
