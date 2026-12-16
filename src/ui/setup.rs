use super::*;

pub(super) fn splash(app: &App, p: &mut Painter) {
    let colors = p.palette();
    brand(p, 906.0, 342.0, 108.0, false);
    let word = p.text_width("Ux", 70) + p.text_width("Photos", 70);
    wordmark(p, (1920.0 - word) / 2., 487.0, 70, 255, true);
    p.text_center(
        app.t(
            "Opening your photo library",
            "Odpiranje knjižnice fotografij",
        ),
        Rect::new(660.0, 654.0, 600.0, 48.0),
        31,
        colors.muted,
    );
}

fn backdrop(p: &mut Painter, images: &mut Vec<ImageKey>, n: u8, rect: Rect, alpha: u8) {
    let colors = p.palette();
    let key = ImageKey(demo::image(n), Quality::Preview);
    p.rect(rect, colors.panel);
    p.cover(&key, rect, false, false, alpha);
    images.push(key);
}

pub(super) fn welcome(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>) {
    #[cfg(feature = "b7-unlock-dev")]
    if app.vault_gate() {
        use crate::app::VaultUi;
        let c = p.palette();
        brand(p, 110., 94., 48., true);
        p.text(
            app.t("Encrypted storage", "Šifrirana shramba"),
            110.,
            315.,
            66,
            c.text,
            1600.,
        );
        let message = match app.vault_ui {
            VaultUi::Checking => app.t(
                "Checking local storage...",
                "Preverjanje lokalne shrambe ...",
            ),
            VaultUi::Locked if app.vault_needs_old_phrase() => app.t(
                "Unlock once with your old passphrase to set a PIN.",
                "Za nastavitev PIN-a enkrat odklenite shrambo s staro geselno frazo.",
            ),
            VaultUi::Locked => app.t("Unlock with your PIN.", "Odklenite s PIN-om."),
            VaultUi::Converting => app.t(
                "Create a PIN to keep your saved sign-in.",
                "Za ohranitev shranjene prijave ustvarite PIN.",
            ),
            VaultUi::Working => app.t(
                "Opening encrypted storage...",
                "Odpiranje šifrirane shrambe ...",
            ),
            _ => app.t(
                "Vault unavailable. No NAS connection was made. Close and reopen UxPhotos.",
                "Shramba ni dostopna. Povezave z NAS ni bilo. Znova odprite UxPhotos.",
            ),
        };
        p.text(message, 112., 426., 35, c.muted, 1660.);
        if matches!(app.vault_ui, VaultUi::Locked | VaultUi::Converting) {
            button(
                app,
                p,
                Action::Vault,
                Rect::new(112., 560., 500., 78.),
                if app.vault_ui == VaultUi::Converting {
                    app.t("Set a 4-digit PIN", "Nastavite 4-mestni PIN")
                } else {
                    app.t("Unlock storage", "Odkleni shrambo")
                },
                true,
            );
        }
        if matches!(
            app.vault_ui,
            VaultUi::Locked | VaultUi::Converting | VaultUi::Unavailable
        ) {
            button(
                app,
                p,
                Action::Back,
                Rect::new(112., 660., 500., 72.),
                app.t("Close UxPhotos", "Zapri UxPhotos"),
                false,
            );
        }
        return;
    }
    let colors = p.palette();
    backdrop(p, images, 0, Rect::new(650.0, 0.0, 1270.0, 1080.0), 255);
    p.scrim(Rect::new(645.0, 0.0, 1100.0, 1080.0), 0.0, 255);
    brand(p, 110.0, 94.0, 48.0, true);
    text(
        p,
        app.t("Your photos,", "Vaše fotografije"),
        109.0,
        326.0,
        100,
        colors.text,
    );
    text(
        p,
        app.t("on the big screen.", "na velikem zaslonu."),
        109.0,
        413.0,
        100,
        colors.text,
    );
    text(
        p,
        app.t(
            "Browse and play your Synology Photos library.",
            "Brskajte po knjižnici Synology Photos.",
        ),
        114.0,
        552.0,
        37,
        colors.muted,
    );
    if app.settings.forget_pending {
        text(
            p,
            app.t(
                "Signed out locally. Saved sign-in removal is pending.",
                "Odjavljeni ste iz aplikacije. Izbris shranjene prijave se ni potrjen.",
            ),
            114.,
            634.,
            27,
            colors.warning,
        );
        button(
            app,
            p,
            Action::RetryForget,
            Rect::new(112., 702., 530., 70.),
            app.t("Retry removal", "Znova poskusi izbris"),
            true,
        );
        button(
            app,
            p,
            Action::TemporarySignIn,
            Rect::new(112., 787., 530., 70.),
            app.t("Sign in for this session", "Prijavi se samo za to sejo"),
            false,
        );
        return;
    }
    let actions = [
        (
            Action::Configure,
            app.t("Connect to Synology", "Poveži se s Synologyjem"),
        ),
        (
            Action::PhoneSignIn,
            app.t("Sign in with phone", "Prijava s telefonom"),
        ),
        (Action::Demo, app.t("Explore demo", "Odpri predstavitev")),
    ];
    let phone = app.phone_sign_in_available();
    for (row, (action, label)) in actions
        .into_iter()
        .filter(|(action, _)| *action != Action::PhoneSignIn || phone)
        .enumerate()
    {
        button(
            app,
            p,
            action,
            Rect::new(112., 655. + row as f32 * 85., 335., 70.),
            label,
            action == Action::Configure,
        );
    }
    text(
        p,
        app.t(
            "Independent Synology Photos client",
            "Neodvisen odjemalec za Synology Photos",
        ),
        114.0,
        972.0,
        25,
        colors.muted,
    );
}

fn field_name(app: &App, field: Field) -> &'static str {
    match field {
        Field::Host => app.t("NAS address", "Naslov NAS"),
        Field::Protocol => app.t("Protocol", "Protokol"),
        Field::Port => app.t("Port", "Vrata"),
        Field::User => app.t("DSM username", "Uporabniško ime DSM"),
        Field::Password => app.t("DSM password", "Geslo DSM"),
        Field::Code => app.t("Verification code", "Potrditvena koda"),
        Field::Search => app.t("Search loaded titles", "Iskanje po naloženih naslovih"),
        #[cfg(feature = "b7-unlock-dev")]
        Field::VaultNew => app.t("Set a 4-digit PIN", "Nastavite 4-mestni PIN"),
        #[cfg(feature = "b7-unlock-dev")]
        Field::VaultConfirm => app.t("Confirm your PIN", "Potrdite PIN"),
        #[cfg(feature = "b7-unlock-dev")]
        Field::VaultUnlock => app.t("Enter your PIN", "Vnesite PIN"),
        #[cfg(feature = "b7-unlock-dev")]
        Field::VaultLegacy => app.t("Enter your old passphrase", "Vnesite staro geselno frazo"),
    }
}

pub(super) fn connect(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>) {
    let colors = p.palette();
    backdrop(p, images, 2, Rect::new(1270.0, 0.0, 650.0, 1080.0), 233);
    p.scrim(Rect::new(1268.0, 0.0, 483.0, 1080.0), 0.0, 255);
    brand(p, 93.0, 52.0, 45.0, true);
    text(
        p,
        if app.setup.needs_otp {
            app.t(
                "Two-factor authentication",
                "Dvofaktorsko preverjanje pristnosti",
            )
        } else {
            app.t("Connect to Synology", "Poveži se s Synologyjem")
        },
        93.0,
        150.0,
        68,
        colors.text,
    );
    text(
        p,
        if app.setup.needs_otp {
            app.t(
                "Enter the verification code from your authenticator app.",
                "Vnesite potrditveno kodo iz aplikacije za preverjanje pristnosti.",
            )
        } else {
            app.t(
                "Use a DSM account with access to Synology Photos.",
                "Uporabite račun DSM z dostopom do Synology Photos.",
            )
        },
        96.0,
        236.0,
        32,
        colors.muted,
    );
    let password = "•".repeat(app.setup.password.chars().count());
    let rows = [
        (
            Field::Host,
            Rect::new(96.0, 320.0, 1065.0, 82.0),
            app.setup.host.clone(),
            app.t("Hostname or IP address", "Ime gostitelja ali naslov IP"),
        ),
        (
            Field::Protocol,
            Rect::new(96.0, 421.0, 520.0, 82.0),
            if app.setup.https {
                "HTTPS".to_owned()
            } else {
                "HTTP".to_owned()
            },
            "",
        ),
        (
            Field::Port,
            Rect::new(638.0, 421.0, 523.0, 82.0),
            app.setup.port.clone(),
            "",
        ),
        (
            Field::User,
            Rect::new(96.0, 522.0, 520.0, 82.0),
            app.setup.user.clone(),
            app.t("Username", "Uporabniško ime"),
        ),
        (
            Field::Password,
            Rect::new(638.0, 522.0, 523.0, 82.0),
            password,
            if app.can_use_saved_password() {
                app.t("Saved password", "Shranjeno geslo")
            } else {
                app.t("Password", "Geslo")
            },
        ),
        (
            Field::Code,
            Rect::new(96.0, 623.0, 1065.0, 82.0),
            "•".repeat(app.setup.otp.len()),
            app.t("One-time code", "Enkratna koda"),
        ),
    ];
    for (field, rect, value, hint) in rows {
        if field == Field::Code && !app.setup.needs_otp {
            continue;
        }
        let selected = app.focus == Action::Field(field);
        if selected {
            p.rounded(rect.inset(-3.0), 15, colors.accent);
        }
        p.rounded(
            rect,
            12,
            if selected {
                colors.panel_high
            } else {
                colors.panel
            },
        );
        p.text(
            field_name(app, field),
            rect.x + 20.0,
            rect.y + 9.0,
            22,
            colors.info,
            rect.w - 40.0,
        );
        p.text(
            if value.is_empty() { hint } else { &value },
            rect.x + 20.0,
            rect.y + 34.0,
            32,
            if value.is_empty() {
                colors.muted
            } else {
                colors.text
            },
            rect.w - 40.0,
        );
        app.hit(Action::Field(field), rect);
    }
    let preference_y = if app.setup.needs_otp { 720.0 } else { 632.0 };
    let temporary = app.temporary_login();
    let address = app.setup.address().ok();
    let certificate_saved = address
        .as_deref()
        .is_some_and(|address| crate::nas_tls::saved(address).is_some());
    let remember_saved = app.remembered_setup();
    let certificate_eligible = app.setup.can_review_local_certificate();
    let cert_ready = address
        .as_deref()
        .is_some_and(|address| !crate::nas_tls::session_only(address));
    let login_ready = app.can_save_login();
    let vault = app.vault_auth();
    if !temporary {
        if app.setup.needs_otp && !vault {
            if app.can_remember_device() || app.setup.trust_device {
                preference(
                    app,
                    p,
                    app.can_remember_device().then_some(Action::TrustDevice),
                    Rect::new(96.0, preference_y, 1065.0, 58.0),
                    app.t("Remember this device", "Zapomni si to napravo"),
                    app.setup.trust_device,
                );
            }
        } else {
            preference(
                app,
                p,
                (!app.setup.busy && (remember_saved || app.can_choose_remember()))
                    .then_some(Action::Remember),
                Rect::new(
                    96.0,
                    preference_y,
                    if app.setup.https && (!vault || certificate_saved) {
                        522.0
                    } else {
                        1065.0
                    },
                    58.0,
                ),
                if app.setup.remember && !remember_saved && !vault {
                    app.t(
                        "Remember Me: pending sign-in",
                        "Zapomni si me: čaka na prijavo",
                    )
                } else {
                    app.t("Remember Me", "Zapomni si me")
                },
                remember_saved || (vault && app.setup.remember),
            );
            if app.setup.https && (!vault || certificate_saved) {
                preference(
                    app,
                    p,
                    (!app.setup.busy
                        && (certificate_saved || (certificate_eligible && cert_ready)))
                        .then_some(Action::SaveCertificate),
                    Rect::new(639.0, preference_y, 522.0, 58.0),
                    if vault {
                        app.t("Trusted NAS certificate", "Zaupanja vredno potrdilo NAS")
                    } else {
                        app.t("Save certificate", "Shrani potrdilo")
                    },
                    certificate_saved,
                );
            }
        }
    }
    let y = preference_y + 73.0;
    button(
        app,
        p,
        Action::Login,
        Rect::new(96.0, y, 341.0, 65.0),
        if app.setup.busy {
            app.t("Connecting…", "Povezovanje …")
        } else if app.setup.needs_otp {
            app.t("Verify and sign in", "Potrdi in se prijavi")
        } else {
            app.t("Sign in", "Prijava")
        },
        true,
    );
    button(
        app,
        p,
        if app.session_recovery {
            Action::RetrySession
        } else {
            Action::Test
        },
        Rect::new(458.0, y, 341.0, 65.0),
        if app.session_recovery {
            app.t("Retry", "Poskusi znova")
        } else {
            app.t("Test connection", "Preizkusi povezavo")
        },
        false,
    );
    button(
        app,
        p,
        Action::Cancel,
        Rect::new(820.0, y, 341.0, 65.0),
        app.t("Back", "Nazaj"),
        false,
    );
    if !app.has_account()
        && !app.setup.busy
        && !app.setup.needs_otp
        && app.phone_sign_in_available()
    {
        button(
            app,
            p,
            Action::PhoneSignIn,
            Rect::new(96.0, y + 77.0, 341.0, 52.0),
            app.t("Sign in with phone", "Prijava s telefonom"),
            false,
        );
    }
    if temporary {
        p.text(
            app.t("Sign in for this session", "Prijavi se samo za to sejo"),
            97.,
            877.,
            26,
            colors.warning,
            1064.,
        );
    } else if vault && !app.setup.needs_otp {
        p.text(
            app.t(
                "Save your DSM password. Unlock each time you open UxPhotos.",
                "Shranite geslo DSM. Odklenite shrambo ob vsakem zagonu UxPhotos.",
            ),
            97.,
            877.,
            24,
            colors.muted,
            1138.,
        );
    } else if !vault && app.setup.remember_prompt() {
        p.text(
            app.t(
                "Select Remember Me again to allow saving a reusable DSM password on this TV.",
                "Znova izberite Zapomni si me, da dovolite shranjevanje gesla DSM na tem TV-ju.",
            ),
            97.,
            865.,
            24,
            colors.warning,
            1138.,
        );
        if !app.setup.https {
            p.text(
                app.t(
                    "Use a trusted local network and a restricted DSM account.",
                    "Uporabite zaupanja vredno lokalno omrežje in omejen račun DSM.",
                ),
                97.,
                892.,
                23,
                colors.warning,
                1138.,
            );
        }
    } else if !vault && !login_ready && !remember_saved {
        let message = if app.login_store_unavailable() {
            app.t(
                "Private sign-in storage is unavailable. Test connection to retry.",
                "Zasebna shramba za prijavo ni na voljo. Za ponovni poskus preizkusite povezavo.",
            )
        } else {
            app.t(
                "Private sign-in storage is starting.",
                "Zasebna shramba za prijavo se zaganja.",
            )
        };
        p.text(message, 97., 877., 24, colors.warning, 1138.);
    } else if !vault && !app.setup.needs_otp && !app.setup.busy && !app.setup.can_request_remember()
    {
        p.text(
            app.t(
                "Enter the NAS address and DSM username to enable Remember Me.",
                "Za možnost Zapomni si me vnesite naslov NAS in uporabniško ime DSM.",
            ),
            97.,
            877.,
            24,
            colors.muted,
            1138.,
        );
    }
    if let Some(error) = app.error {
        let message = app::error_text(app.settings.language, error);
        let description = if let Error::Dsm(code) = error {
            format!("{message} (DSM {code})")
        } else {
            message.to_owned()
        };
        p.text(&description, 97., 921., 30, colors.warning, 1114.);
    } else if app.setup.tested {
        text(
            p,
            app.t(
                "Synology Photos is reachable.",
                "Synology Photos je dosegljiv.",
            ),
            97.0,
            921.0,
            30,
            colors.accent,
        );
    }
    if app.can_inspect_certificate() {
        button(
            app,
            p,
            Action::InspectCertificate,
            Rect::new(96., 965., 421., 61.),
            app.t("Review NAS certificate", "Preglej potrdilo NAS"),
            false,
        );
    }
    if app.show_http_login_notice() {
        let message = if vault {
            app.t(
                "HTTP is not encrypted. Use only a trusted network.",
                "HTTP ni šifriran. Uporabite samo zaupanja vredno omrežje.",
            )
        } else if app.setup.warn_http_sign_in() {
            app.t(
                "Select Sign in again to send credentials over HTTP.",
                "Za pošiljanje podatkov za prijavo prek HTTP znova izberite Prijava.",
            )
        } else {
            app.t(
                "HTTP sends sign-in details without encryption.",
                "HTTP pošilja prijavne podatke brez šifriranja.",
            )
        };
        p.text(message, 97., 1030., 23, colors.warning, 1138.);
    } else if app.setup.temporary_certificate {
        p.text(
            app.t(
                "Certificate trusted until the app closes.",
                "Potrdilo je zaupanja vredno do zaprtja aplikacije.",
            ),
            97.,
            1030.,
            23,
            colors.muted,
            1138.,
        );
    } else if !vault
        && app.setup.https
        && address.is_some()
        && !certificate_eligible
        && app.error.is_none()
    {
        p.text(
            app.t(
                "Use a local NAS IP address to save its certificate.",
                "Za shranjevanje potrdila vnesite lokalni naslov IP naprave NAS.",
            ),
            97.,
            1030.,
            23,
            colors.muted,
            1138.,
        );
    } else if !vault && certificate_eligible && !cert_ready && app.error.is_none() {
        p.text(app.t(
            "Private certificate storage is unavailable. You can verify trust for this session only.",
            "Zasebna shramba potrdil ni na voljo. Potrdilo lahko preverite samo za to sejo.",
        ), 97., 1030., 23, colors.warning, 1138.);
    }
    if app.settings.local_only && !app.setup.busy {
        button(
            app,
            p,
            Action::OpenConnectionSettings,
            Rect::new(855., 955., 306., 61.),
            app.t("Connection settings", "Nastavitve povezave"),
            false,
        );
    }
}

fn preference(
    app: &mut App,
    p: &mut Painter,
    action: Option<Action>,
    rect: Rect,
    label: &str,
    enabled: bool,
) {
    let colors = p.palette();
    let radius = crate::appearance::RADIUS_CONTROL;
    if Some(app.focus) == action {
        p.focus_ring(rect, radius, colors.panel_high);
    } else {
        p.glass(rect, radius);
    }
    let label_width = rect.w - 139.0;
    let size = [28, 26, 24, 22]
        .into_iter()
        .find(|&size| p.text_width(label, size) <= label_width)
        .unwrap_or(22);
    p.text(
        label,
        rect.x + 19.0,
        rect.cy() - f32::from(size) * 0.53,
        size,
        if action.is_some() {
            colors.text
        } else {
            colors.muted
        },
        label_width,
    );
    let state = Rect::new(rect.x + rect.w - 115.0, rect.y + 11.0, 99.0, rect.h - 22.0);
    p.rounded(
        state,
        14,
        if enabled {
            colors.accent
        } else {
            colors.panel_high
        },
    );
    let state_label = if enabled {
        app.t("Enabled", "Vklopljeno")
    } else {
        app.t("Off", "Izklopljeno")
    };
    let state_size = [21, 19, 17, 15, 13]
        .into_iter()
        .find(|&size| p.text_width(state_label, size) <= state.w - 12.0)
        .unwrap_or(13);
    p.text_center(
        state_label,
        state,
        state_size,
        if enabled { colors.bg } else { colors.text },
    );
    if let Some(action) = action {
        app.hit(action, rect);
    }
}

pub(super) fn certificate(app: &mut App, p: &mut Painter) {
    let c = p.palette();
    app.hits.clear();
    let panel = Rect::new(333., 170., 1254., 730.);
    p.rect(Rect::FULL, [0, 0, 0, 190]);
    p.glass(panel, crate::appearance::RADIUS_PANEL);
    let dialog = app.certificate_dialog.as_ref().unwrap();
    let verify = dialog.verifying;
    let session_only = app.certificate_session_only(&dialog.address);
    let cert = &dialog.certificate;
    let title = if verify {
        app.t("Verify NAS certificate", "Preverite potrdilo NAS")
    } else {
        app.t("Trusted NAS certificate", "Zaupanja vredno potrdilo NAS")
    };
    p.text(title, 391., 217., 49, c.text, 1138.);
    let instruction = if verify {
        if crate::nas_tls::saved(&dialog.address).is_some() {
            app.t(
                "The NAS certificate has changed. Check the new fingerprint independently.",
                "Potrdilo NAS se je spremenilo. Neodvisno preverite nov prstni odtis.",
            )
        } else if app.vault_auth() {
            if session_only {
                app.t(
                    "Verify fingerprint. Trust ends when UxPhotos closes.",
                    "Preverite prstni odtis. Zaupanje velja do zaprtja UxPhotos.",
                )
            } else {
                app.t(
                    "Verify fingerprint before trusting this NAS.",
                    "Preverite prstni odtis, preden zaupate temu NAS-u.",
                )
            }
        } else if session_only {
            app.t(
                "Check the fingerprint independently. Trust lasts until the app closes.",
                "Neodvisno preverite prstni odtis. Zaupanje velja do zaprtja aplikacije.",
            )
        } else if matches!(
            app.setup.certificate_issue,
            Some(crate::nas_tls::Issue::Name | crate::nas_tls::Issue::NoIpSan)
        ) {
            app.t(
                "The address is outside the certificate identity. Check the fingerprint independently.",
                "Naslov ni v identiteti potrdila. Neodvisno preverite prstni odtis.",
            )
        } else {
            app.t(
                "The issuer is untrusted. Check the fingerprint independently before trusting.",
                "Izdajatelj ni zaupanja vreden. Preden zaupate, neodvisno preverite prstni odtis.",
            )
        }
    } else {
        app.t(
            "This certificate is trusted only for the endpoint shown here.",
            "Potrdilo je zaupanja vredno samo za tukaj prikazani naslov.",
        )
    };
    p.text(instruction, 391., 295., 27, c.muted, 1138.);
    let endpoint = crate::synology::server(&dialog.address).ok().map_or_else(
        || dialog.address.clone(),
        |url| {
            format!(
                "https://{}:{}",
                url.host_str().unwrap_or_default(),
                url.port_or_known_default().unwrap_or(443)
            )
        },
    );
    let values = [
        (app.t("NAS endpoint", "Naslov NAS"), endpoint.as_str()),
        (app.t("Subject", "Subjekt"), cert.subject.as_str()),
        (app.t("Issuer", "Izdajatelj"), cert.issuer.as_str()),
        (app.t("Valid from", "Velja od"), cert.from.as_str()),
        (app.t("Valid until", "Velja do"), cert.until.as_str()),
    ];
    for (index, (label, value)) in values.into_iter().enumerate() {
        let y = 357. + index as f32 * 46.;
        p.text(label, 391., y, 27, c.muted, 300.);
        p.text(
            if value.is_empty() {
                app.t("Unavailable", "Ni na voljo")
            } else {
                value
            },
            698.,
            y,
            27,
            c.text,
            830.,
        );
    }
    p.text(
        app.t("SHA-256 fingerprint", "Prstni odtis SHA-256"),
        391.,
        602.,
        27,
        c.muted,
        300.,
    );
    for (line, value) in cert.lines().iter().enumerate() {
        p.text(value, 698., 599. + line as f32 * 48., 30, c.text, 830.);
    }
    button(
        app,
        p,
        Action::Back,
        Rect::new(391., 785., 314., 65.),
        app.t("Cancel", "Prekliči"),
        false,
    );
    let confirm = if verify {
        if session_only {
            app.t("Trust for this session", "Zaupaj za to sejo")
        } else if app.vault_auth() {
            app.t("Verify and save", "Preveri in shrani")
        } else {
            app.t("Confirm and save certificate", "Potrdi in shrani potrdilo")
        }
    } else {
        app.t("Remove saved trust", "Odstrani shranjeno zaupanje")
    };
    button(
        app,
        p,
        Action::ConfirmCertificate,
        Rect::new(1008., 785., 520., 65.),
        confirm,
        false,
    );
}

pub(super) fn phone(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    brand(p, 118.0, 94.0, 49.0, true);
    p.text(
        app.t("Sign in with phone", "Prijava s telefonom"),
        118.0,
        210.0,
        77,
        colors.text,
        1150.0,
    );
    p.text(
        app.phone_status.label(app.settings.language),
        122.0,
        312.0,
        38,
        colors.accent,
        1120.0,
    );
    if let Some(session) = &app.phone {
        let size = session.qr.size();
        let scale = (440 / (size + 8)).max(1);
        let span = f32::from((scale * (size + 8)) as i16);
        let base = Rect::new(1235.0, 222.0, span, span);
        p.rounded(base.inset(-20.0), 18, colors.panel_high);
        qr_code(p, &session.qr, base.x, base.y, 440);
        p.text(
            app.t(
                "Scan the QR code. Keep your phone and TV on the same network.",
                "Skenirajte QR kodo. Telefon in TV naj bosta v istem omrežju.",
            ),
            122.0,
            410.0,
            31,
            colors.text,
            1045.0,
        );
        p.text(&session.manual_url, 122.0, 477.0, 33, colors.muted, 1050.0);
        p.text(
            app.t(
                "If your browser warns about the certificate, use manual sign-in.",
                "Če brskalnik opozori na potrdilo, uporabite ročno prijavo.",
            ),
            122.,
            690.,
            26,
            colors.muted,
            1070.,
        );
        p.text(
            app.t("Pairing code", "Koda za povezavo"),
            122.0,
            555.0,
            27,
            colors.muted,
            600.0,
        );
        p.text(&session.code, 122.0, 602.0, 63, colors.text, 500.0);
        if !matches!(app.phone_status, crate::pairing::Status::Connecting) {
            let seconds = app
                .phone_seconds
                .unwrap_or_else(|| session.seconds_remaining(Instant::now()));
            let label = app.t("Code expires in", "Koda poteče čez");
            p.text(
                &format!("{label} {}:{:02}", seconds / 60, seconds % 60),
                503.,
                629.,
                29,
                colors.muted,
                570.,
            );
        }
    } else {
        p.text(
            app.t(
                "The phone must trust the TV’s HTTPS certificate before you enter credentials.",
                "Telefon mora zaupati potrdilu HTTPS televizorja, preden vnesete podatke za prijavo.",
            ),
            122.0,
            410.0,
            30,
            colors.muted,
            1650.0,
        );
        p.glass(Rect::new(122., 476., 1220., 244.), 24);
        p.text(
            app.t("Set up local pairing", "Nastavite krajevno povezovanje"),
            156.,
            501.,
            35,
            colors.text,
            1150.,
        );
        for (i, label) in [
            app.t(
                "Use a TV hostname your phone can reach on the same network.",
                "Uporabite ime televizorja, ki je telefonu dosegljivo v istem omrežju.",
            ),
            app.t(
                "Install the TV certificate and key as described in the UxPhotos setup guide.",
                "Namestite potrdilo in ključ televizorja po navodilih za UxPhotos.",
            ),
            app.t(
                "Use a trusted HTTPS address for the Synology NAS.",
                "Za napravo Synology NAS uporabite zaupanja vreden naslov HTTPS.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 559. + 44. * i as f32;
            p.text(&format!("{}.", i + 1), 156., y, 25, colors.accent, 36.);
            p.text(label, 196., y, 26, colors.muted, 1100.);
        }
    }
    button(
        app,
        p,
        Action::ManualSignIn,
        Rect::new(122.0, 772.0, 328.0, 68.0),
        app.t("Sign in manually", "Ročna prijava"),
        true,
    );
    button(
        app,
        p,
        Action::PhoneRegenerate,
        Rect::new(468.0, 772.0, 329.0, 68.0),
        if matches!(app.phone_status, crate::pairing::Status::Unavailable(_)) {
            app.t("Retry setup", "Znova preveri nastavitev")
        } else {
            app.t("Generate new code", "Ustvari novo kodo")
        },
        false,
    );
    button(
        app,
        p,
        Action::Back,
        Rect::new(815.0, 772.0, 180.0, 68.0),
        app.t("Cancel", "Prekliči"),
        false,
    );
}

#[cfg(feature = "b7-unlock-dev")]
fn pin_keyboard(app: &mut App, p: &mut Painter) {
    let c = p.palette();
    let kb = app.keyboard.as_ref().unwrap();
    let count = kb.text.len();
    let title = field_name(app, kb.field);
    let is_new = kb.field == Field::VaultNew;
    p.glass(
        Rect::new(514.0, 94.0, 892.0, 892.0),
        crate::appearance::RADIUS_PANEL,
    );
    p.text_center(title, Rect::new(562.0, 132.0, 796.0, 56.0), 43, c.text);
    if is_new {
        let warning = app.t(
            "A PIN deters casual use. It does not protect a copied vault file.",
            "PIN odvrne od priložnostne uporabe. Kopirane datoteke shrambe ne zaščiti.",
        );
        let area = Rect::new(562.0, 202.0, 796.0, 65.0);
        if p.text_width(warning, 24) <= area.w {
            p.text_center(warning, area, 24, c.muted);
        } else {
            // Keep the entire security warning visible in longer translations.
            let midpoint = warning.len() / 2;
            let split = warning
                .match_indices(char::is_whitespace)
                .min_by_key(|(i, _)| i.abs_diff(midpoint))
                .map(|(i, _)| i)
                .unwrap_or_else(|| {
                    warning
                        .char_indices()
                        .nth(warning.chars().count() / 2)
                        .map_or(warning.len(), |(i, _)| i)
                });
            let (left, right) = warning.split_at(split);
            for (row, line) in [left, right.trim_start()].into_iter().enumerate() {
                p.text_center(
                    line,
                    Rect::new(area.x, area.y + row as f32 * 32.0, area.w, 32.0),
                    24,
                    c.muted,
                );
            }
        }
    }
    for i in 0..4 {
        let slot = Rect::new(793.0 + i as f32 * 88.0, 283.0, 70.0, 76.0);
        p.rounded(slot, 12, c.bg);
        if i < count {
            p.text_center("•", slot, 40, c.text);
        }
    }
    let digits = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    let keys = [1, 2, 3, 4, 5, 6, 7, 8, 9, 43, 0, app::KEY_DONE];
    for (i, id) in keys.into_iter().enumerate() {
        let label = match id {
            43 => app.t("Delete", "Izbriši"),
            app::KEY_DONE => app.t("Done", "Končano"),
            _ => digits[id],
        };
        button(
            app,
            p,
            Action::Keyboard(id),
            Rect::new(
                598.0 + (i % 3) as f32 * 248.0,
                391.0 + (i / 3) as f32 * 107.0,
                228.0,
                85.0,
            ),
            label,
            id == app::KEY_DONE && count == 4,
        );
    }
    button(
        app,
        p,
        Action::Keyboard(app::KEY_CANCEL),
        Rect::new(598.0, 819.0, 724.0, 79.0),
        app.t("Cancel", "Prekliči"),
        false,
    );
}

pub(super) fn keyboard(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    app.hits.clear();
    p.rect(Rect::FULL, [0, 0, 0, 181]);
    #[cfg(feature = "b7-unlock-dev")]
    if app
        .keyboard
        .as_ref()
        .is_some_and(|kb| kb.field.is_vault_pin())
    {
        pin_keyboard(app, p);
        return;
    }
    let panel = Rect::new(348.0, 147.0, 1224.0, 786.0);
    p.glass(panel, crate::appearance::RADIUS_PANEL);
    let kb = app.keyboard.as_ref().unwrap();
    let title = field_name(app, kb.field);
    let visible = kb.visible;
    let password = kb.field == Field::Password;
    let value = kb.value();
    let letters: Vec<_> = (0..40)
        .filter_map(|i| kb.letter(i).map(|c| (i, c.to_string())))
        .collect();
    p.text(title, 403.0, 190.0, 49, colors.text, 1090.0);
    p.rounded(Rect::new(403.0, 269.0, 1113.0, 77.0), 10, colors.bg);
    p.text(
        if value.is_empty() { "▏" } else { &value },
        425.0,
        292.0,
        34,
        colors.text,
        1060.0,
    );
    for (i, label) in letters {
        let rect = Rect::new(
            403.0 + (i % 10) as f32 * 112.0,
            386.0 + (i / 10) as f32 * 91.0,
            101.0,
            74.0,
        );
        button(app, p, Action::Keyboard(i), rect, &label, false);
    }
    let controls = [
        (app::KEY_START, app.t("Shift", "Dvigni"), 123.0),
        (41, app.t("Symbols", "Simboli"), 151.0),
        (42, app.t("Space", "Presledek"), 172.0),
        (43, app.t("Delete", "Izbriši"), 140.0),
        (app::KEY_DONE, app.t("Done", "Končano"), 143.0),
        (app::KEY_CANCEL, app.t("Cancel", "Prekliči"), 140.0),
        (
            46,
            if visible {
                app.t("Hide", "Skrij")
            } else {
                app.t("Show", "Pokaži")
            },
            145.0,
        ),
    ];
    let mut x = 403.0;
    for (id, label, w) in controls {
        if id == 46 && !password {
            continue;
        }
        button(
            app,
            p,
            Action::Keyboard(id),
            Rect::new(x, 765.0, w, 70.0),
            label,
            id == app::KEY_DONE,
        );
        x += w + 15.0;
    }
}
