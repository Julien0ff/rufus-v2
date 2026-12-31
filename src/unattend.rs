//! Fichier de réponses `autounattend.xml` lu par l'installateur de Windows.
use crate::image::Arch;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    /// Ex. `fr-FR`.
    pub name: String,
    /// Ex. `040c:0000040c`.
    pub keyboard: String,
    /// Ex. `Romance Standard Time`.
    pub timezone: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unattend {
    pub local_user: Option<String>,
    pub bypass_tpm: bool,
    pub locale: Option<Locale>,
    pub no_telemetry: bool,
    pub no_bitlocker: bool,
}

const RESERVED: [&str; 12] = ["administrator", "administrateur", "guest", "invité", "system", "defaultaccount",
    "wdagutilityaccount", "con", "nul", "prn", "aux", "none"];

pub fn check_user(u: &str) -> Result<(), &'static str> {
    if u.trim().is_empty() { return Err("Indiquez un nom d’utilisateur pour le compte local."); }
    if u != u.trim() || u.ends_with('.') { return Err("Le nom d’utilisateur ne peut pas commencer ou finir par un espace, ni finir par un point."); }
    if u.chars().count() > 20 { return Err("Le nom d’utilisateur est limité à 20 caractères."); }
    if u.chars().any(|c| c.is_control() || "\"/\\[]:;|=,+*?<>@%".contains(c)) { return Err("Le nom d’utilisateur contient un caractère interdit par Windows."); }
    if RESERVED.contains(&u.to_lowercase().as_str()) { return Err("Ce nom d’utilisateur est réservé par Windows."); }
    Ok(())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `None` si aucune option n'est demandée. `ui_lang` : langue contenue dans l'image.
pub fn xml(o: &Unattend, arch: Arch, ui_lang: Option<&str>) -> Option<String> {
    if *o == Unattend::default() { return None; }
    let arch = match arch { Arch::X64 => "amd64", Arch::Arm64 => "arm64", Arch::X86 => "x86" };
    let comp = |name: &str, body: String| format!(
        "    <component name=\"{name}\" processorArchitecture=\"{arch}\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\">\n{body}    </component>\n");
    let cmds = |tag: &str, list: &[String]| -> String {
        let body: String = list.iter().enumerate().map(|(n, c)| format!(
            "        <RunSynchronousCommand wcm:action=\"add\"><Order>{}</Order><Path>{}</Path></RunSynchronousCommand>\n", n + 1, esc(c))).collect();
        format!("      <{tag}>\n{body}      </{tag}>\n")
    };
    let reg = |k: &str, v: &str| format!("reg add \"{k}\" /v {v} /t REG_DWORD /d 1 /f");
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<unattend xmlns=\"urn:schemas-microsoft-com:unattend\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">\n");
    let mut pass = |name: &str, body: String| if !body.is_empty() { out += &format!("  <settings pass=\"{name}\">\n{body}  </settings>\n") };

    if o.bypass_tpm {
        // Sans clé de produit déclarée, l'installateur s'arrêterait sur une erreur : il doit la demander.
        let key = "      <UserData>\n        <ProductKey><Key>00000-00000-00000-00000-00000</Key><WillShowUI>Always</WillShowUI></ProductKey>\n        <AcceptEula>true</AcceptEula>\n      </UserData>\n";
        let c: Vec<_> = ["BypassTPMCheck", "BypassSecureBootCheck", "BypassRAMCheck"].iter().map(|v| reg(r"HKLM\SYSTEM\Setup\LabConfig", v)).collect();
        pass("windowsPE", comp("Microsoft-Windows-Setup", key.to_string() + &cmds("RunSynchronous", &c)));
    }

    let mut sp = vec![];
    if o.local_user.is_some() { sp.push(reg(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE", "BypassNRO")) }
    if o.no_bitlocker { sp.push(reg(r"HKLM\SYSTEM\CurrentControlSet\Control\BitLocker", "PreventDeviceEncryption")) }
    if !sp.is_empty() { pass("specialize", comp("Microsoft-Windows-Deployment", cmds("RunSynchronous", &sp))) }

    let mut oobe = String::new();
    if let Some(l) = &o.locale {
        let ui = ui_lang.unwrap_or(&l.name);
        oobe += &comp("Microsoft-Windows-International-Core", format!(
            "      <InputLocale>{}</InputLocale>\n      <SystemLocale>{n}</SystemLocale>\n      <UILanguage>{}</UILanguage>\n      <UserLocale>{n}</UserLocale>\n",
            esc(&l.keyboard), esc(ui), n = esc(&l.name)));
    }
    let mut shell = String::new();
    if o.no_telemetry || o.local_user.is_some() {
        shell += "      <OOBE>\n";
        if o.local_user.is_some() { shell += "        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>\n" }
        if o.no_telemetry { shell += "        <ProtectYourPC>3</ProtectYourPC>\n" }
        shell += "      </OOBE>\n";
    }
    if let Some(l) = &o.locale { shell += &format!("      <TimeZone>{}</TimeZone>\n", esc(&l.timezone)) }
    if let Some(u) = &o.local_user {
        let u = esc(u);
        shell += &format!("      <UserAccounts><LocalAccounts><LocalAccount wcm:action=\"add\">\n        <Name>{u}</Name><DisplayName>{u}</DisplayName><Group>Administrators</Group>\n        <Password><Value></Value><PlainText>true</PlainText></Password>\n      </LocalAccount></LocalAccounts></UserAccounts>\n");
    }
    if !shell.is_empty() { oobe += &comp("Microsoft-Windows-Shell-Setup", shell) }
    pass("oobeSystem", oobe);
    out += "</unattend>\n";
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_asked_nothing_written() { assert!(xml(&Unattend::default(), Arch::X64, None).is_none()); }

    #[test]
    fn full_file() {
        let o = Unattend { local_user: Some("Léa & Tom".into()), bypass_tpm: true, no_telemetry: true, no_bitlocker: true,
            locale: Some(Locale { name: "fr-FR".into(), keyboard: "040c:0000040c".into(), timezone: "Romance Standard Time".into() }) };
        let x = xml(&o, Arch::Arm64, Some("en-US")).unwrap();
        for s in ["BypassTPMCheck", "BypassSecureBootCheck", "BypassRAMCheck", "BypassNRO", "PreventDeviceEncryption", "<ProtectYourPC>3<",
            "<Name>Léa &amp; Tom</Name>", "<UILanguage>en-US<", "<UserLocale>fr-FR<", "<InputLocale>040c:0000040c<", "Romance Standard Time",
            "arm64", "reg add &quot;HKLM\\SYSTEM\\Setup\\LabConfig&quot;"] { assert!(x.contains(s), "{s}\n{x}") }
        assert!(!x.contains("amd64"));
        for t in ["unattend", "settings", "component", "OOBE", "UserAccounts", "RunSynchronous", "RunSynchronousCommand"] {
            let open = x.matches(&format!("<{t}>")).count() + x.matches(&format!("<{t} ")).count();
            assert_eq!(open, x.matches(&format!("</{t}>")).count(), "{t}");
        }
    }

    #[test]
    fn only_what_is_asked() {
        let x = xml(&Unattend { bypass_tpm: true, ..Default::default() }, Arch::X64, None).unwrap();
        assert!(!x.contains("oobeSystem") && !x.contains("specialize") && !x.contains("LocalAccount"));
    }

    #[test]
    fn user_names() {
        assert!(check_user("Jean-Marc").is_ok());
        for bad in ["", "  ", "a/b", "x<y", "Administrateur", "fin.", "un nom vraiment trop long"] { assert!(check_user(bad).is_err(), "{bad}") }
    }
}
