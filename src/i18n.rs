use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    Greek,
    English,
}

impl Language {
    pub fn display_name(self) -> &'static str {
        match self {
            Language::Greek => "Ελληνικά",
            Language::English => "English",
        }
    }
}

/// Detect whether the OS locale is Greek (`el` / `el-GR` / `el_GR`).
/// Returns `Language::Greek` on Greek Windows/Linux, otherwise `Language::English`.
pub fn detect_system_language() -> Language {
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buf = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
        if len > 1 {
            let locale = String::from_utf16_lossy(&buf[..(len as usize - 1)]).to_lowercase();
            if locale.starts_with("el") {
                return Language::Greek;
            }
            return Language::English;
        }
    }

    #[cfg(not(windows))]
    {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
            if let Ok(val) = std::env::var(var) {
                let lower = val.trim().to_lowercase();
                if !lower.is_empty() && lower != "c" && lower != "posix" {
                    if lower.starts_with("el") {
                        return Language::Greek;
                    }
                    return Language::English;
                }
            }
        }
    }

    Language::English
}

pub struct Strings {
    pub drag_to_edge_tip: &'static str,
    pub add_app_tooltip: &'static str,
    pub control_menu_tip: &'static str,
    pub settings_and_icons_tip: &'static str,
    pub pin_tip: &'static str,
    pub unpin_tip: &'static str,
    pub minimize_tip: &'static str,
    pub close_tip: &'static str,
    pub drop_here_hint: &'static str,
    pub added_single_toast: &'static str,
    pub save_error_prefix: &'static str,
    #[allow(dead_code)]
    pub ctx_open: &'static str,
    #[allow(dead_code)]
    pub ctx_open_folder: &'static str,
    #[allow(dead_code)]
    pub ctx_copy_path: &'static str,
    #[allow(dead_code)]
    pub ctx_edit: &'static str,

    // Edges
    pub edge_bottom: &'static str,
    pub edge_top: &'static str,
    pub edge_left: &'static str,
    pub edge_right: &'static str,

    // Manager window
    pub manager_title: &'static str,
    pub tab_icons: &'static str,
    pub tab_appearance: &'static str,
    pub btn_add_app: &'static str,
    pub btn_add_separator: &'static str,
    pub btn_add_separator_tip: &'static str,
    pub btn_manual_add: &'static str,
    pub btn_import_taskbar: &'static str,
    pub btn_import_taskbar_tip: &'static str,
    pub icons_hint: &'static str,
    pub edit_app_title: &'static str,
    pub new_app_title: &'static str,
    pub label_name: &'static str,
    pub hint_name: &'static str,
    pub label_path: &'static str,
    pub hint_path: &'static str,
    pub btn_browse: &'static str,
    pub label_custom_icon: &'static str,
    pub hint_custom_icon: &'static str,
    pub btn_choose: &'static str,
    pub btn_auto: &'static str,
    pub btn_save: &'static str,
    pub btn_cancel: &'static str,
    pub empty_apps_msg: &'static str,
    pub separator_row_label: &'static str,
    pub btn_delete: &'static str,
    pub btn_delete_tip: &'static str,
    pub btn_edit: &'static str,
    pub tip_move_down: &'static str,
    pub tip_move_up: &'static str,
    pub dlg_pick_app_title: &'static str,
    pub dlg_filter_apps: &'static str,
    pub dlg_filter_all: &'static str,
    pub dlg_pick_icon_title: &'static str,
    pub dlg_filter_icons: &'static str,

    // Appearance tab
    pub sec_position: &'static str,
    pub position_drag_hint: &'static str,
    pub chk_always_on_top: &'static str,
    pub chk_hover_labels: &'static str,
    pub sec_size_shape: &'static str,
    pub label_icon_size: &'static str,
    pub label_magnification: &'static str,
    pub label_corner_radius: &'static str,
    pub label_edge_margin: &'static str,
    pub ctrl_scroll_hint: &'static str,
    pub sec_theme_colors: &'static str,
    pub label_mode: &'static str,
    pub label_presets: &'static str,
    pub label_colors_dark: &'static str,
    pub label_colors_light: &'static str,
    pub label_opacity: &'static str,
    pub label_dock_bg: &'static str,
    pub label_accent: &'static str,
    pub label_control_icons: &'static str,
    pub label_tooltip_bg: &'static str,
    pub label_tooltip_text: &'static str,
    pub btn_reset_colors: &'static str,

    // Language & Updates
    pub sec_language_updates: &'static str,
    pub label_language: &'static str,
    pub chk_auto_updates: &'static str,
    pub btn_check_updates: &'static str,
    pub btn_update_now: &'static str,
    pub btn_open_release: &'static str,
    pub update_checking: &'static str,
    pub update_up_to_date: &'static str,
    pub update_downloading: &'static str,
    pub update_installing: &'static str,
    pub update_available_prefix: &'static str,
    pub update_new_version_tip: &'static str,
    pub current_version_label: &'static str,
}

pub fn tr(lang: Language) -> &'static Strings {
    match lang {
        Language::Greek => &GREEK,
        Language::English => &ENGLISH,
    }
}

pub fn added_multi_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::Greek => format!("Προστέθηκαν {count} εφαρμογές στο Ribbon"),
        Language::English => format!("Added {count} applications to Ribbon"),
    }
}

static GREEK: Strings = Strings {
    drag_to_edge_tip: "Σύρετε σε οποιαδήποτε άκρη της οθόνης",
    add_app_tooltip: "Προσθήκη εφαρμογής",
    control_menu_tip: "Μενού ελέγχου",
    settings_and_icons_tip: "Ρυθμίσεις & Εικονίδια",
    pin_tip: "Καρφίτσωμα πάνω από τις εφαρμογές",
    unpin_tip: "Ξεκαρφίτσωμα από πάνω",
    minimize_tip: "Ελαχιστοποίηση",
    close_tip: "Κλείσιμο",
    drop_here_hint: "+ Αφήστε εδώ για προσθήκη στο Ribbon",
    added_single_toast: "Προστέθηκε η εφαρμογή (τελικός στόχος)",
    save_error_prefix: "Σφάλμα αποθήκευσης",
    ctx_open: "Άνοιγμα",
    ctx_open_folder: "Άνοιγμα φακέλου",
    ctx_copy_path: "Αντιγραφή διαδρομής",
    ctx_edit: "Επεξεργασία...",

    edge_bottom: "Κάτω",
    edge_top: "Επάνω",
    edge_left: "Αριστερά",
    edge_right: "Δεξιά",

    manager_title: "myRibbon — Επεξεργασία Εικονιδίων & Ρυθμίσεις",
    tab_icons: "Εικονίδια & Εφαρμογές",
    tab_appearance: "Εμφάνιση, Χρώματα & Θέση",
    btn_add_app: "+ Προσθήκη εφαρμογής...",
    btn_add_separator: "+ Διαχωριστικό ( | )",
    btn_add_separator_tip: "Προσθέτει απαλή διαχωριστική γραμμή ομάδας όπως στο iMac Dock",
    btn_manual_add: "Χειροκίνητη προσθήκη",
    btn_import_taskbar: "Εισαγωγή από Taskbar",
    btn_import_taskbar_tip: "Φορτώνει τις καρφιτσωμένες εφαρμογές από τη γραμμή εργασιών",
    icons_hint: "Συμβουλή: Σύρετε οποιαδήποτε συντόμευση (Drag & Drop) πάνω στο Ribbon — το myRibbon εντοπίζει αυτόματα το τελικό εκτελέσιμο αρχείο. Χρησιμοποιήστε «+ Διαχωριστικό» και τα βελάκια ▲/▼ για ομαδοποίηση.",
    edit_app_title: "Επεξεργασία εφαρμογής",
    new_app_title: "Νέα εφαρμογή",
    label_name: "Όνομα:",
    hint_name: "π.χ. Firefox",
    label_path: "Διαδρομή:",
    hint_path: r"C:\...\app.exe ή .lnk",
    btn_browse: "Αναζήτηση...",
    label_custom_icon: "Προσαρμοσμένο εικονίδιο:",
    hint_custom_icon: "(Προαιρετικό — αυτόματο από το σύστημα)",
    btn_choose: "Επιλογή...",
    btn_auto: "Αυτόματο",
    btn_save: "Αποθήκευση",
    btn_cancel: "Ακύρωση",
    empty_apps_msg: "Δεν υπάρχουν ακόμη εφαρμογές στο Ribbon.",
    separator_row_label: "────────  Διαχωριστικό ομάδας  ────────",
    btn_delete: "Διαγραφή",
    btn_delete_tip: "Αφαίρεση από το Ribbon",
    btn_edit: "Επεξεργασία",
    tip_move_down: "Μετακίνηση κάτω / δεξιά",
    tip_move_up: "Μετακίνηση επάνω / αριστερά",
    dlg_pick_app_title: "Επιλογή εφαρμογής ή συντόμευσης",
    dlg_filter_apps: "Εφαρμογές & Συντομεύσεις",
    dlg_filter_all: "Όλα τα αρχεία",
    dlg_pick_icon_title: "Επιλογή εικονιδίου",
    dlg_filter_icons: "Εικονίδια & Εικόνες",

    sec_position: "Θέση στην οθόνη",
    position_drag_hint: "Μπορείτε επίσης να σύρετε το Ribbon από τη λαβή (6 τελείες) σε οποιαδήποτε άκρη της οθόνης.",
    chk_always_on_top: "Καρφίτσωμα πάντα πάνω από τις εφαρμογές",
    chk_hover_labels: "Εμφάνιση ονόματος εφαρμογής στο πέρασμα του ποντικιού",
    sec_size_shape: "Μέγεθος Εικονιδίων & Σχήμα",
    label_icon_size: "Μέγεθος εικονιδίων:",
    label_magnification: "Μεγέθυνση hover (iMac):",
    label_corner_radius: "Στρογγυλεμένες άκρες:",
    label_edge_margin: "Απόσταση από την άκρη:",
    ctrl_scroll_hint: "Συμβουλή: Κρατήστε Ctrl + ροδέλα ποντικιού πάνω στο Ribbon για άμεση αυξομείωση μεγέθους.",
    sec_theme_colors: "Θέμα & Παραμετροποίηση Χρωμάτων",
    label_mode: "Λειτουργία:",
    label_presets: "Έτοιμα προφίλ χρωμάτων:",
    label_colors_dark: "Χρώματα για Dark Mode:",
    label_colors_light: "Χρώματα για Light Mode:",
    label_opacity: "Αδιαφάνεια φόντου:",
    label_dock_bg: "Χρώμα φόντου Ribbon:",
    label_accent: "Χρώμα έμφασης (Accent):",
    label_control_icons: "Εικονίδια ελέγχου:",
    label_tooltip_bg: "Φόντο ετικέτας (Tooltip):",
    label_tooltip_text: "Κείμενο ετικέτας:",
    btn_reset_colors: "Επαναφορά προεπιλεγμένων χρωμάτων",

    sec_language_updates: "Γλώσσα & Ενημερώσεις",
    label_language: "Γλώσσα (Language):",
    chk_auto_updates: "Αυτόματος έλεγχος για νέες εκδόσεις κατά την εκκίνηση",
    btn_check_updates: "Έλεγχος για ενημερώσεις",
    btn_update_now: "Ενημέρωση τώρα",
    btn_open_release: "Σελίδα Release",
    update_checking: "Έλεγχος για ενημερώσεις...",
    update_up_to_date: "Έχετε την πιο πρόσφατη έκδοση.",
    update_downloading: "Λήψη ενημέρωσης...",
    update_installing: "Εκκίνηση εγκατάστασης ενημέρωσης...",
    update_available_prefix: "Διαθέσιμη νέα έκδοση:",
    update_new_version_tip: "Διαθέσιμη νέα έκδοση! Κλικ για Ρυθμίσεις",
    current_version_label: "Τρέχουσα έκδοση:",
};

static ENGLISH: Strings = Strings {
    drag_to_edge_tip: "Drag to any screen edge",
    add_app_tooltip: "Add application",
    control_menu_tip: "Control menu",
    settings_and_icons_tip: "Settings & Icons",
    pin_tip: "Pin above other windows",
    unpin_tip: "Unpin from top",
    minimize_tip: "Minimize",
    close_tip: "Close",
    drop_here_hint: "+ Drop here to add to Ribbon",
    added_single_toast: "Application added (final target)",
    save_error_prefix: "Save error",
    ctx_open: "Open",
    ctx_open_folder: "Open containing folder",
    ctx_copy_path: "Copy path",
    ctx_edit: "Edit...",

    edge_bottom: "Bottom",
    edge_top: "Top",
    edge_left: "Left",
    edge_right: "Right",

    manager_title: "myRibbon — Icon Manager & Settings",
    tab_icons: "Icons & Applications",
    tab_appearance: "Appearance, Colors & Position",
    btn_add_app: "+ Add application...",
    btn_add_separator: "+ Divider ( | )",
    btn_add_separator_tip: "Adds a subtle macOS-style group divider line",
    btn_manual_add: "Add manually",
    btn_import_taskbar: "Import from Taskbar",
    btn_import_taskbar_tip: "Loads pinned applications from the system taskbar",
    icons_hint: "Tip: Drag & Drop any shortcut onto the Ribbon — myRibbon automatically resolves the final executable. Use «+ Divider» and ▲/▼ arrows to group apps.",
    edit_app_title: "Edit application",
    new_app_title: "New application",
    label_name: "Name:",
    hint_name: "e.g. Firefox",
    label_path: "Path:",
    hint_path: r"C:\...\app.exe or .lnk",
    btn_browse: "Browse...",
    label_custom_icon: "Custom icon:",
    hint_custom_icon: "(Optional — automatic system icon)",
    btn_choose: "Choose...",
    btn_auto: "Auto",
    btn_save: "Save",
    btn_cancel: "Cancel",
    empty_apps_msg: "No applications in the Ribbon yet.",
    separator_row_label: "────────  Group Divider  ────────",
    btn_delete: "Delete",
    btn_delete_tip: "Remove from Ribbon",
    btn_edit: "Edit",
    tip_move_down: "Move down / right",
    tip_move_up: "Move up / left",
    dlg_pick_app_title: "Select application or shortcut",
    dlg_filter_apps: "Applications & Shortcuts",
    dlg_filter_all: "All files",
    dlg_pick_icon_title: "Select icon",
    dlg_filter_icons: "Icons & Images",

    sec_position: "Screen Position",
    position_drag_hint: "You can also drag the Ribbon by the 6-dot handle to any screen edge.",
    chk_always_on_top: "Pin always on top of other windows",
    chk_hover_labels: "Show application name on hover",
    sec_size_shape: "Icon Size & Shape",
    label_icon_size: "Icon size:",
    label_magnification: "Hover magnification (iMac):",
    label_corner_radius: "Corner radius:",
    label_edge_margin: "Margin from screen edge:",
    ctrl_scroll_hint: "Tip: Hold Ctrl + mouse wheel over the Ribbon to resize icons on the fly.",
    sec_theme_colors: "Theme & Color Customization",
    label_mode: "Mode:",
    label_presets: "Color presets:",
    label_colors_dark: "Dark Mode colors:",
    label_colors_light: "Light Mode colors:",
    label_opacity: "Background opacity:",
    label_dock_bg: "Ribbon background color:",
    label_accent: "Accent color:",
    label_control_icons: "Control icons:",
    label_tooltip_bg: "Tooltip background:",
    label_tooltip_text: "Tooltip text:",
    btn_reset_colors: "Reset default colors",

    sec_language_updates: "Language & Updates",
    label_language: "Language:",
    chk_auto_updates: "Automatically check for updates on startup",
    btn_check_updates: "Check for updates",
    btn_update_now: "Update now",
    btn_open_release: "Release page",
    update_checking: "Checking for updates...",
    update_up_to_date: "You are up to date.",
    update_downloading: "Downloading update...",
    update_installing: "Launching update installer...",
    update_available_prefix: "New version available:",
    update_new_version_tip: "New version available! Click to open Settings",
    current_version_label: "Current version:",
};
