//! English is the source language; the key is the English text itself.
//!
//! A language is one file in `lang/` plus one line in `LOCALES`. The file holds `@meta = value` lines (how the language
//! names its days and months, which plural rule it follows) and `English = translation` lines. Forms of a number
//! are a line with `one|many` as the key and one form per `|` as the value. The number goes in front, or where a form has `{}`.
//!
//! The `@add_` lines are what somebody writes in that language when they add an appointment or a timer: words or phrases with
//! commas between them. They are understood next to the English ones.
use crate::config::Lang;
use std::collections::HashMap;
#[cfg(not(test))]
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

/// What the user's setting says to follow the system.
pub const AUTO: &str = "auto";

/// The one that is always there, and the one every text falls back to.
const SOURCE: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// Always the same.
    One,
    /// `1` against the rest.
    OneOther,
    /// 0 and 1 against the rest.
    French,
    /// 1, 2-4, the rest.
    Czech,
    /// 1, 2-4, the rest, with the teens as the rest.
    Polish,
    /// 1 and 21, 2-4 and 22-24, the rest, with the teens as the rest.
    EastSlavic,
    /// 1, then 0 and what ends in 01-19, the rest.
    Romanian,
    /// What ends in 01, in 02, in 03 and 04, the rest.
    Slovenian,
    /// 1 and 21, 2-9 and 22-29, the rest, with the teens as the rest.
    Lithuanian,
    /// 1 and 21 against the rest, with 11 as the rest.
    Latvian,
}
impl Rule {
    fn form(self, n: u64) -> usize {
        match (self, n % 10, n % 100) {
            (Rule::One, ..) => 0,
            (Rule::OneOther, ..) => (n != 1) as usize,
            (Rule::French, ..) => (n > 1) as usize,
            (Rule::Czech, ..) => match n {
                1 => 0,
                2..=4 => 1,
                _ => 2,
            },
            (Rule::Polish, ..) if n == 1 => 0,
            (Rule::EastSlavic, 1, t) if t != 11 => 0,
            (Rule::Polish | Rule::EastSlavic, 2..=4, t) if !(12..=14).contains(&t) => 1,
            (Rule::Polish | Rule::EastSlavic, ..) => 2,
            (Rule::Romanian, ..) if n==1=>0,
            (Rule::Romanian, _, t)=>2-(n==0||(1..=19).contains(&t)) as usize,
            (Rule::Slovenian, _, t @ 1..=4)=>(t as usize-1).min(2),
            (Rule::Slovenian, ..)=>3,
            (Rule::Lithuanian, _, 11..=19)|(Rule::Lithuanian,0,_)=>2,
            (Rule::Lithuanian,1,_)=>0,
            (Rule::Lithuanian,..)=>1,
            (Rule::Latvian,1,t)=>(t==11) as usize,
            (Rule::Latvian,..)=>1,
        }
    }
    #[cfg(test)]
    fn forms(self) -> usize {
        match self {
            Rule::One => 1,
            Rule::OneOther | Rule::French | Rule::Latvian => 2,
            Rule::Czech | Rule::Polish | Rule::EastSlavic | Rule::Romanian | Rule::Lithuanian => 3,
            Rule::Slovenian=>4,
        }
    }
}

type Phrases = Vec<&'static str>;
/// What somebody writes to add something, see `quickadd`.
#[derive(Default)]
pub struct Words {
    pub today: Phrases,
    pub tomorrow: Phrases,
    pub after_tomorrow: Phrases,
    /// From Monday on.
    pub days: Vec<Phrases>,
    /// Those of the days that are also ordinary words.
    pub short: Phrases,
    /// Stand before a day or a time and go with it, such as "on".
    pub joiners: Phrases,
    /// Those of them that only stand before a time.
    pub at: Phrases,
    pub am: Phrases,
    pub pm: Phrases,
    /// Between the hour and the minutes, or after the hour, such as `h` in `15h30`.
    pub clock: Phrases,
    /// Written together with a day or a time in front of them, such as the `に` of `明日に`.
    pub particles: Phrases,
    /// Words are not kept apart.
    pub no_spaces: bool,
    pub hours: Phrases,
    pub minutes: Phrases,
    pub seconds: Phrases,
    pub timer: Phrases,
}
impl Words {
    fn set(&mut self, name: &str, value: &'static str) {
        let list = |v: &'static str| v.split(',').map(str::trim).filter(|w| !w.is_empty()).collect::<Phrases>();
        let to = match name {
            "today" => &mut self.today,
            "tomorrow" => &mut self.tomorrow,
            "after_tomorrow" => &mut self.after_tomorrow,
            "days" => return self.days = value.split('|').map(list).collect(),
            "short" => &mut self.short,
            "joiners" => &mut self.joiners,
            "at" => &mut self.at,
            "am" => &mut self.am,
            "pm" => &mut self.pm,
            "clock" => &mut self.clock,
            "particles" => &mut self.particles,
            "spaces" => return self.no_spaces = value == "no",
            "hours" => &mut self.hours,
            "minutes" => &mut self.minutes,
            "seconds" => &mut self.seconds,
            "timer" => &mut self.timer,
            _ => return,
        };
        *to = list(value);
    }
}

/// What the `@` lines at the top of a file say.
struct Head {
    name: &'static str,
    /// What Windows calls it, such as `pl`, or `zh-TW` and `zh-HK`. The code, when the file does not say.
    tags: Vec<&'static str>,
    rule: Rule,
    decimal_comma: bool,
    /// `{}%`, unless the sign stands elsewhere.
    percent: &'static str,
    /// Optional 0.7.1 catalogue templates for new LTR locales. The old
    /// catalogues omit this key and retain exact AM/PM formatting.
    half_days:[&'static str;2],
    /// How a date is written, with `{weekday}`, `{day}` and `{month}`.
    long_date: &'static str,
    /// The same with `{month}` and `{year}`.
    month_year: &'static str,
    months: Vec<&'static str>,
    months_nominative: Vec<&'static str>,
    days: Vec<&'static str>,
    days_short: Vec<&'static str>,
    /// What stands for days, hours, minutes and seconds.
    units: Vec<&'static str>,
    words: Words,
}
struct Texts {
    one: HashMap<&'static str, &'static str>,
    forms: HashMap<&'static str, Vec<&'static str>>,
    english_aliases: OnceLock<HashMap<&'static str, Vec<&'static str>>>,
}

fn list(v: &'static str) -> Vec<&'static str> {
    v.split('|').map(str::trim).collect()
}

/// The `key = value` lines that begin with `@`, or the others.
fn lines(source: &'static str, head: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    let lines = source.lines().skip_while(move |l| !head && l.starts_with('@')).take_while(move |l| !head || l.starts_with('@'));
    lines.filter_map(|l| l.trim_start_matches('@').split_once(" = ")).map(|(k, v)| (k, v.trim()))
}

impl Head {
    fn parse(source: &'static str) -> Head {
        let mut c = Head {
            name: "",
            tags: vec![],
            rule: Rule::OneOther,
            decimal_comma: false,
            percent: "{}%",
            half_days:["{} AM","{} PM"],
            long_date: "{weekday}, {month} {day}",
            month_year: "{month} {year}",
            months: vec![],
            months_nominative: vec![],
            days: vec![],
            days_short: vec![],
            units: vec![],
            words: Words::default(),
        };
        for (key, value) in lines(source, true) {
            match key {
                "name" => c.name = value,
                "tags" => c.tags = list(value),
                "plural" => {
                    c.rule = match value {
                        "one" => Rule::One,
                        "french" => Rule::French,
                        "czech" => Rule::Czech,
                        "polish" => Rule::Polish,
                        "east-slavic" => Rule::EastSlavic,
                        "romanian"=>Rule::Romanian,
                        "slovenian"=>Rule::Slovenian,
                        "lithuanian"=>Rule::Lithuanian,
                        "latvian"=>Rule::Latvian,
                        _ => Rule::OneOther,
                    }
                }
                "decimal" => c.decimal_comma = value == ",",
                "percent" => c.percent = value,
                "half_days"=>{
                    let forms=list(value);
                    if let [am,pm]=forms.as_slice(){if [am,pm].iter().all(|f|f.matches("{}").count()==1){c.half_days=[*am,*pm];}}
                }
                "long_date" => c.long_date = value,
                "month_year" => c.month_year = value,
                "months" => c.months = list(value),
                "months_nominative" => c.months_nominative = list(value),
                "days" => c.days = list(value),
                "days_short" => c.days_short = list(value),
                "units" => c.units = list(value),
                k => {
                    if let Some(k) = k.strip_prefix("add_") {
                        c.words.set(k, value);
                    }
                }
            }
        }
        c
    }
}
impl Texts {
    fn parse(source: &'static str) -> Texts {
        let (forms, one): (Vec<_>, Vec<_>) = lines(source, false).partition(|(k, _)| k.contains('|'));
        Texts { one: one.into_iter().collect(), forms: forms.into_iter().map(|(k, v)| (k, list(v))).collect(), english_aliases: OnceLock::new() }
    }
}

pub struct Locale {
    /// The fork's typed persisted locale. The code matches its serialized form.
    pub lang: Lang,
    pub code: &'static str,
    source: &'static str,
    /// Read when they are needed: of most languages that is only the head, to find the one Windows is in.
    head: OnceLock<Head>,
    texts: OnceLock<Texts>,
}
impl Locale {
    const fn new(lang: Lang, source: &'static str) -> Locale {
        Locale { lang, code: lang.code(), source, head: OnceLock::new(), texts: OnceLock::new() }
    }
    fn head(&self) -> &Head {
        self.head.get_or_init(|| Head::parse(self.source))
    }
    fn texts(&self) -> &Texts {
        self.texts.get_or_init(|| Texts::parse(self.source))
    }
    pub fn words(&self) -> &Words {
        &self.head().words
    }
    /// In its own language, as the list of languages shows it.
    pub fn name(&self) -> &'static str {
        self.head().name
    }
}

macro_rules! languages {
    ($($lang:ident => $code:literal),+ $(,)?) => {
        static LOCALES: [Locale; [$($code),*].len()] = [$(Locale::new(Lang::$lang, include_str!(concat!("lang/", $code, ".txt")))),*];
    };
}
// First 16 are the exact established upstream 0.6.0 catalogues and indices;
// existing pl.txt and ru.txt remain overlays. Append the 22 new LTR catalogues
// directly from upstream 0.7.1 (Arabic/Persian require separate RTL work).
languages!(En => "en", Cs => "cs", De => "de", Es => "es", Fr => "fr", It => "it",
    Hu => "hu", Pl => "pl", Pt => "pt", Vi => "vi", Tr => "tr", Ru => "ru",
    Ja => "ja", ZhCn => "zh-cn", ZhTw => "zh-tw", Ko => "ko",
    Bg=>"bg",Bn=>"bn",Ca=>"ca",Da=>"da",El=>"el",Et=>"et",Fi=>"fi",Hi=>"hi",Hr=>"hr",Id=>"id",Kk=>"kk",
    Lt=>"lt",Lv=>"lv",Nb=>"nb",Nl=>"nl",Ro=>"ro",Sk=>"sk",Sl=>"sl",Sr=>"sr",Sv=>"sv",Th=>"th",Uk=>"uk");

pub fn locales() -> &'static [Locale] {
    &LOCALES
}
pub fn find(code: &str) -> Option<&'static Locale> {
    LOCALES.iter().find(|l| l.code == code)
}

// The UI and workers share one resolved language in production. Core tests
// have independent thread-local selections, including typed-language state.
#[cfg(not(test))]
static LANGUAGE: AtomicUsize = AtomicUsize::new(SOURCE);
#[cfg(not(test))]
static TYPED: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
thread_local! {
    static LANGUAGE: std::cell::Cell<usize> = const { std::cell::Cell::new(SOURCE) };
    static TYPED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
fn active_index() -> usize {
    #[cfg(not(test))]
    { LANGUAGE.load(Ordering::Relaxed) }
    #[cfg(test)]
    { LANGUAGE.get() }
}
fn typed_mask() -> u64 {
    #[cfg(not(test))]
    { TYPED.load(Ordering::Relaxed) }
    #[cfg(test)]
    { TYPED.get() }
}
fn current() -> &'static Locale { &LOCALES[active_index()] }

pub fn set_language(lang: Lang) {
    let lang = lang.resolve(Lang::En);
    let at = LOCALES.iter().position(|l| l.lang == lang).unwrap_or(SOURCE);
    #[cfg(not(test))]
    LANGUAGE.store(at, Ordering::Relaxed);
    #[cfg(test)]
    LANGUAGE.set(at);
}
pub fn language() -> Lang { current().lang }
pub fn language_code() -> &'static str {
    current().code
}
/// The tag of the language in use, for what draws the letters: the same sign looks different in Chinese and Japanese.
pub fn tag() -> &'static str {
    let c = current();
    c.head().tags.first().copied().unwrap_or(c.code)
}
/// Which of the languages Windows means by a name such as `pl-PL`.
fn place(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase().replace('_', "-");
    let fits = |tag: &str| name.strip_prefix(tag.to_ascii_lowercase().as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')).then_some(tag.len());
    // The most precise one: `zh-TW` rather than `zh`.
    let best = |l: &Locale| if l.head().tags.is_empty() { fits(l.code) } else { l.head().tags.iter().filter_map(|t| fits(t)).max() };
    LOCALES.iter().enumerate().filter_map(|(i, l)| Some((best(l)?, i))).max_by_key(|x| x.0).map(|x| x.1)
}
/// The language Windows shows itself in, by its name there. English if it is none of ours.
pub fn detect(name: &str) -> Lang {
    LOCALES[place(name).unwrap_or(SOURCE)].lang
}

/// Sets the languages the user writes in, by Windows keyboard names. These do
/// not change the selected display language or regional decimal convention.
pub fn set_typed(names: &[String]) {
    let mask = names.iter().filter_map(|n| place(n)).fold(0u64, |all, i| all | 1u64 << i);
    #[cfg(not(test))]
    TYPED.store(mask, Ordering::Relaxed);
    #[cfg(test)]
    TYPED.set(mask);
}
/// What the user chose, or the language of the system for `auto` and for what is no longer known.
pub fn resolve(setting: &str, system: &str) -> &'static str {
    find(setting).or_else(|| find(system)).unwrap_or(&LOCALES[SOURCE]).code
}
pub fn decimal_comma() -> bool {
    current().head().decimal_comma
}

// Do not edit or replace the fork's original catalogs. Their exact values
// override upstream values (including overlapping keys) for existing users.
fn legacy_table(lang: Lang) -> Option<&'static HashMap<&'static str, &'static str>> {
    static PL: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static RU: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let (slot, data) = match lang {
        Lang::Pl => (&PL, include_str!("pl.txt")),
        Lang::Ru => (&RU, include_str!("ru.txt")),
        _ => return None,
    };
    Some(slot.get_or_init(|| data.lines().filter_map(|l| l.split_once(" = ")).filter(|(key, value)| !key.is_empty() && !value.is_empty()).collect()))
}

// Keep the forward catalog unchanged while also indexing its keys for search.
macro_rules! supplemental_texts {
    ($($key:literal => ($ru:literal, $pl:literal $(,)?),)*) => {
        fn extra(lang: Lang, key: &str) -> Option<&'static str> {
            let (ru, pl) = match key { $($key => ($ru, $pl),)* _ => return None };
            match lang { Lang::Ru => Some(ru), Lang::Pl => Some(pl), _ => None }
        }
        const EXTRA_KEYS: &[&str] = &[$($key),*];
    };
}

supplemental_texts! {
    "History preview only: {} text/file-list entries, {} copied pictures (unpinned). Login codes excluded; nothing is deleted." => ("Только предварительная оценка: {} записей текста/списков файлов и {} скопированных изображений (незакреплённых). Коды входа исключены; ничего не удаляется.", "Tylko podgląd: {} wpisów tekstu/list plików i {} skopiowanych obrazów (nieprzypiętych). Bez kodów logowania; nic nie jest usuwane."),
    "Above hypothetical text/file-list and picture count limits:" => ("Сверх гипотетического лимита числа записей текста/списков файлов и изображений:", "Powyżej hipotetycznych limitów liczby wpisów tekstu/list plików i obrazów:"),
    "Older than:" => ("Старше:", "Starsze niż:"),
    "{} days" => ("{} дн.", "{} dni"),
    "Age unknown for {} entries" => ("Возраст {} записей неизвестен", "Nieznany wiek {} wpisów"),
    "Current entry and byte limits stay unchanged." => ("Текущие лимиты по числу записей и размеру не меняются.", "Bieżące limity liczby wpisów i rozmiaru pozostają bez zmian."),
    "History preview unavailable. Nothing was changed." => ("Предварительная оценка истории недоступна. Ничего не изменено.", "Podgląd historii niedostępny. Nic nie zmieniono."),
    "Discord control unavailable. Try again." => ("Управление Discord недоступно. Повторите попытку.", "Sterowanie Discord niedostępne. Spróbuj ponownie."),
    "Discord did not confirm the change. Check in Discord." => ("Discord не подтвердил изменение. Проверьте в Discord.", "Discord nie potwierdził zmiany. Sprawdź w Discordzie."),
    "Discord Voice" => ("Голос Discord", "Głos Discord"),
    "Combine voice controls" => ("Объединить управление голосом", "Połącz sterowanie głosem"),
    "Move microphone and headphones together; each has its own switch" => ("Перемещать микрофон и наушники вместе; у каждого своя кнопка", "Przesuwaj mikrofon i słuchawki razem; każdy ma osobny przełącznik"),
    "Load more tracks" => ("Загрузить ещё треки", "Wczytaj więcej utworów"),
    "Loaded {loaded} of {total} items" => ("Загружено {loaded} из {total}", "Wczytano {loaded} z {total}"),
    "No matches in loaded tracks" => ("В загруженных треках совпадений нет", "Brak wyników w wczytanych utworach"),
    "Filter loaded tracks or press Enter to search Spotify" => ("Фильтр загруженных треков; Enter — поиск в Spotify", "Filtruj wczytane utwory lub naciśnij Enter, aby szukać w Spotify"),
    "Collection display limit reached" => ("Достигнут предел списка", "Osiągnięto limit wyświetlania"),
    "Spotify collection changed. Refresh and retry." => ("Коллекция Spotify изменилась. Обновите список и повторите.", "Kolekcja Spotify zmieniła się. Odśwież i spróbuj ponownie."),
    "Spotify continuation unavailable. Refresh and retry." => ("Продолжение списка Spotify недоступно. Обновите и повторите.", "Dalsze utwory są niedostępne. Odśwież i spróbuj ponownie."),
    "Hibernate" => ("Гибернация", "Hibernacja"),
    "Show Hibernate" => ("Показывать гибернацию", "Pokaż hibernację"),
    "Only when available in Windows power options" => ("Только если доступна в параметрах питания Windows", "Tylko gdy dostępna w opcjach zasilania Windows"),

        "Volume keys sound" => ("Звук клавиш громкости", "Dźwięk klawiszy głośności"),
        "Only when Smooth handles physical system volume keys." => ("Только когда Smooth обрабатывает физические клавиши громкости системы.", "Tylko gdy Smooth obsługuje fizyczne klawisze głośności systemu."),

        "Group brightness slider" => ("Общий ползунок яркости", "Wspólny suwak jasności"),
        "Apply only to supported visible displays; individual sliders remain" => ("Только для поддерживаемых видимых экранов; отдельные ползунки сохраняются", "Tylko obsługiwane widoczne ekrany; osobne suwaki pozostają"),
        "Supported displays" => ("Поддерживаемые экраны", "Obsługiwane ekrany"),
        "Set group brightness" => ("Установить общую яркость", "Ustaw wspólną jasność"),
        "Apply group brightness" => ("Применить общую яркость", "Zastosuj wspólną jasność"),
        "Reached / read back" => ("Достигнуто / считано", "Osiągnięto / odczytano"),
        "Group brightness not fully verified" => ("Изменение общей яркости не подтверждено полностью", "Nie potwierdzono w pełni wspólnej jasności"),
        "Applying group brightness…" => ("Применение общей яркости…", "Ustawianie wspólnej jasności…"),
        "Choose a target, then Apply" => ("Выберите значение и нажмите Применить", "Wybierz wartość i zastosuj"),
        "Recent items (read only)"=>("Недавние элементы (только просмотр)","Ostatnie elementy (tylko podgląd)"),
        "Reading recent items…"=>("Читаю недавние элементы…","Wczytywanie ostatnich elementów…"),
        "Recent items are disabled in Windows"=>("Недавние элементы отключены в Windows","Ostatnie elementy są wyłączone w Windows"),
        "No recent items"=>("Нет недавних элементов","Brak ostatnich elementów"),
        "Recent items unavailable"=>("Недавние элементы недоступны","Ostatnie elementy są niedostępne"),
        "Disk activity volume" => ("Диск для отображения активности", "Dysk do wyświetlania aktywności"),
        "First disk (default)" => ("Первый диск (по умолчанию)", "Pierwszy dysk (domyślnie)"),
        "Selected disk unavailable" => ("Выбранный диск недоступен", "Wybrany dysk niedostępny"),
        "Show the activity island to measure available disks" => ("Покажите панель активности для измерения доступных дисков", "Pokaż panel aktywności, aby zmierzyć dostępne dyski"),
        "Pause music visualization in battery saver" => ("Останавливать визуализацию музыки при энергосбережении", "Wstrzymuj wizualizację muzyki podczas oszczędzania energii"),
        "Playback and controls stay unchanged" => ("Воспроизведение и управление не меняются", "Odtwarzanie i sterowanie bez zmian"),
        "Windows battery saver: decorative waveform paused" => ("Энергосбережение Windows: декоративная аудиоволна приостановлена", "Oszczędzanie energii Windows: dekoracyjna fala dźwiękowa wstrzymana"),
        "Date" => ("Дата", "Data"),
        "Network speeds" => ("Скорость сети", "Prędkość sieci"),
        "Bytes per second" => ("Байты в секунду", "Bajty na sekundę"),
        "Bits per second (SI)" => ("Биты в секунду (СИ)", "Bity na sekundę (SI)"),
        "bit/s" => ("бит/с", "bit/s"),
        "kbit/s" => ("кбит/с", "kbit/s"),
        "Mbit/s" => ("Мбит/с", "Mbit/s"),
        "Gbit/s" => ("Гбит/с", "Gbit/s"),
        "Tbit/s" => ("Тбит/с", "Tbit/s"),
        "Pbit/s" => ("Пбит/с", "Pbit/s"),
        "Ebit/s" => ("Эбит/с", "Ebit/s"),
        "Metric display" => ("Вид показателей", "Widok wskaźników"),
        "CPU, memory, disks and network only" => ("Только процессор, память, диски и сеть", "Tylko procesor, pamięć, dyski i sieć"),
        "Number only" => ("Только число", "Tylko liczby"),
        "Full" => ("Полный", "Pełny"),
        "Hide from All apps"=>("Скрыть из списка всех приложений","Ukryj z listy wszystkich aplikacji"),
        "Show in All apps"=>("Показывать во всех приложениях","Pokaż na liście wszystkich aplikacji"),
        "Hidden in All apps"=>("Скрытые из списка всех приложений","Ukryte na liście wszystkich aplikacji"),
        "Still searchable; pins and the taskbar are unchanged"=>("Поиск, закрепления и панель задач не изменяются","Wyszukiwanie, przypięcia i pasek zadań pozostają bez zmian"),
        "Shift + click opens new window"=>("Shift + клик открывает новое окно","Shift + kliknięcie otwiera nowe okno"),
        "Only ordinary known taskbar apps"=>("Только обычные известные приложения на панели задач","Tylko zwykłe rozpoznane aplikacje na pasku zadań"),
        "Accounts of one service together" => ("Аккаунты одного сервиса вместе", "Konta jednej usługi razem"),
        "Each account keeps its own limits" => ("Лимиты каждого аккаунта отдельно", "Każde konto zachowuje własne limity"),
        "Recycle Bin"=>("Корзина","Kosz"),
        "Open the Recycle Bin when the apps strip has room"=>("Открывать корзину, если на панели приложений есть место","Otwórz Kosz, gdy na pasku aplikacji jest miejsce"),
        "Experimental touchscreen"=>("Экспериментальный сенсорный ввод","Eksperymentalna obsługa dotyku"),
        "Tap, list scroll and keyboard only; use a mouse for tray and dragging"=>("Касания, прокрутка списков и клавиатура; для трея и перетаскивания используйте мышь","Tylko stuknięcia, przewijanie list i klawiatura; zasobnik i przeciąganie obsługuj myszą"),
        "Hover previews"=>("Предпросмотр при наведении","Podgląd po najechaniu"),
        "Only when pointing at apps"=>("Только при наведении на приложения","Tylko po najechaniu na aplikacje"),
        "Several windows"=>("Несколько окон","Kilka okien"),
        "Compact account display" => ("Компактный вид аккаунтов", "Kompaktowy widok kont"),
        "Separate rings" => ("Отдельные кольца", "Osobne pierścienie"),
        "Marked numbers" => ("Числа с меткой", "Liczby ze znacznikiem"),
        "Session and week together" => ("Сессия и неделя вместе", "Sesja i tydzień razem"),
        "Each account has a ring of its own, the session around the week" => ("Для каждого аккаунта свое кольцо: сессия снаружи, неделя внутри", "Każde konto ma własne pierścienie: sesja na zewnątrz, tydzień wewnątrz"),
        "Not reported" => ("Нет данных", "Brak danych"),
        "Classic" => ("Классический", "Klasyczny"),
        "Press Ctrl+Esc to open Windows Start, then return to Smooth." => ("Нажмите Ctrl+Esc, чтобы открыть меню «Пуск» Windows, затем вернитесь в Smooth.", "Naciśnij Ctrl+Esc, aby otworzyć menu Start systemu Windows, a następnie wróć do Smooth."),
        "Windows 11 Start pin reader unavailable; cached or local Smooth pins are kept." => ("Чтение закреплений Windows 11 недоступно; сохранённые закрепления Smooth остаются.", "Odczyt przypięć Start systemu Windows 11 jest niedostępny; zachowano lokalne lub zapisane przypięcia Smooth."),
        "Secondary calendar" => ("Дополнительный календарь", "Kalendarz dodatkowy"),
        "Show secondary months" => ("Показывать месяцы дополнительного календаря", "Pokaż miesiące kalendarza dodatkowego"),
        "Standalone Calendar only. Event dates and week view stay Gregorian." => ("Только отдельное окно календаря. Даты событий и вид недели остаются григорианскими.", "Tylko w osobnym Kalendarzu. Daty wydarzeń i widok tygodnia pozostają gregoriańskie."),
        "Persian calendar" => ("Персидский календарь", "Kalendarz perski"),
        "Hebrew calendar" => ("Еврейский календарь", "Kalendarz hebrajski"),
        "Islamic calendar (Umm al-Qura)" => ("Исламский календарь (Умм аль-Кура)", "Kalendarz islamski (Umm al-Qura)"),
        "Civil day labels, 1950–2050; events stay Gregorian" => ("Подписи гражданских дат, 1950–2050; события остаются в григорианском календаре", "Etykiety dat cywilnych, 1950–2050; wydarzenia pozostają gregoriańskie"),
        "The earlier version shows only the Gregorian calendar." => ("Предыдущая версия показывает только григорианский календарь.", "Wcześniejsza wersja pokazuje tylko kalendarz gregoriański."),
        "Size of Start" => ("Размер меню «Пуск»", "Rozmiar menu Start"),
        "Where Start opens" => ("Расположение меню «Пуск»", "Położenie menu Start"),
        "Original position" => ("Как раньше", "Jak wcześniej"),
        "At the pill" => ("У капсулы", "Przy pigułce"),
        "In the middle" => ("По центру экрана", "Na środku ekranu"),
        "At its button" => ("У кнопки «Пуск»", "Przy przycisku Start"),
        "Uses the original layout if the display cannot fit it" => ("При нехватке места на экране используется прежний вид", "Gdy brakuje miejsca na ekranie, używany jest poprzedni układ"),
        "The earlier version uses the original Start size and position." => ("Предыдущая версия использует прежние размер и положение меню «Пуск».", "Wcześniejsza wersja używa pierwotnego rozmiaru i położenia menu Start."),
        "Start folder shortcuts" => ("Ярлыки папок в меню «Пуск»", "Skróty folderów w menu Start"),
        "Documents, Downloads and Pictures beside the power buttons" => ("Документы, загрузки и изображения рядом с кнопками питания", "Dokumenty, Pobrane i Obrazy obok przycisków zasilania"),
        "Documents" => ("Документы", "Dokumenty"),
        "Downloads" => ("Загрузки", "Pobrane"),
        "Pictures" => ("Изображения", "Obrazy"),
        "The earlier version does not show the Start folder shortcuts." => ("В предыдущей версии нет ярлыков папок в меню «Пуск».", "Wcześniejsza wersja nie pokazuje skrótów folderów w menu Start."),
        "Virtual desktop indicator"=>("Индикатор виртуальных рабочих столов","Wskaźnik pulpitów wirtualnych"),
        "Show confirmed desktop number and count; Win + Tab opens Task View"=>("Показывать подтверждённый номер и число рабочих столов; Win + Tab открывает представление задач","Pokazuj potwierdzony numer i liczbę pulpitów; Win + Tab otwiera widok zadań"),
        "Desktop number unavailable"=>("Номер рабочего стола недоступен","Numer pulpitu niedostępny"),
        "Desktop {current} of {count}"=>("Рабочий стол {current} из {count}","Pulpit {current} z {count}"),
        "Win + Tab: Task View"=>("Win + Tab: представление задач","Win + Tab: widok zadań"),
        "Import, export and review default appearance" => ("Импорт, экспорт и просмотр стандартного оформления", "Import, eksport i podgląd domyślnego wyglądu"),
        "Settings not saved. Retrying…" => ("Настройки не сохранены. Повторяем попытку…", "Nie zapisano ustawień. Ponawianie…"),
        "Default appearance" => ("Оформление по умолчанию", "Domyślny wygląd"),
        "Review only visual colours and effects; layout and font are kept" => ("Только цвета и эффекты; расположение и шрифт сохраняются", "Tylko kolory i efekty; układ oraz czcionka bez zmian"),
        "Review default appearance" => ("Просмотреть оформление по умолчанию", "Sprawdź domyślny wygląd"),
        "Discard appearance preview" => ("Отменить просмотр оформления", "Odrzuć podgląd wyglądu"),
        "Apply reviewed appearance" => ("Применить выбранное оформление", "Zastosuj sprawdzony wygląd"),
        "Undo last reviewed settings" => ("Отменить последнее применение настроек", "Cofnij ostatnie zastosowane ustawienia"),
        "Included" => ("Включено", "Uwzględniono"),
        "Excluded" => ("Исключено", "Pominięto"),
        "Select settings to review" => ("Выберите параметры для просмотра", "Wybierz ustawienia do sprawdzenia"),
        "AI" => ("ИИ", "AI"),
        "Current" => ("Текущие", "Obecne"),
        "Export" => ("Экспорт", "Eksportuj"),
        "Interface scale" => ("Масштаб интерфейса", "Skala interfejsu"),
        "Review" => ("Просмотреть", "Przejrzyj"),
        "Status" => ("Статус", "Stan"),
        "Portable settings file" => ("Переносимые настройки", "Przenośne ustawienia"),
        "Appearance, layout and display preferences only" => ("Только оформление, расположение и параметры отображения", "Tylko wygląd, układ i opcje wyświetlania"),
        "Choose a local settings file…" => ("Выберите локальный файл настроек…", "Wybierz lokalny plik ustawień…"),
        "Save portable settings" => ("Сохранить переносимые настройки", "Zapisz przenośne ustawienia"),
        "A new JSON file; existing files are not replaced" => ("Новый файл JSON без перезаписи существующих", "Nowy plik JSON, bez nadpisywania"),
        "Read portable settings" => ("Прочитать переносимые настройки", "Wczytaj przenośne ustawienia"),
        "Choose a file, then review changes before applying" => ("Выберите файл и проверьте изменения перед применением", "Wybierz plik i sprawdź zmiany przed zastosowaniem"),
        "Choose portable settings file" => ("Выбрать файл переносимых настроек", "Wybierz plik przenośnych ustawień"),
        "Save portable settings as a new file" => ("Сохранить переносимые настройки в новый файл", "Zapisz przenośne ustawienia w nowym pliku"),
        "Portable settings saved" => ("Переносимые настройки сохранены", "Zapisano przenośne ustawienia"),
        "File read. Review the settings before applying." => ("Файл прочитан. Проверьте настройки перед применением.", "Plik odczytany. Sprawdź ustawienia przed zastosowaniem."),
        "Unsupported portable file, path or setting" => ("Неподдерживаемый файл, путь или параметр", "Nieobsługiwany plik, ścieżka lub ustawienie"),
        "Choose a new filename; existing files are not replaced" => ("Выберите новое имя; существующие файлы не перезаписываются", "Wybierz nową nazwę; istniejące pliki nie są nadpisywane"),
        "Could not read or finish writing the settings file" => ("Не удалось прочитать или полностью записать файл настроек", "Nie udało się odczytać lub zapisać całego pliku ustawień"),
        "Settings changed; review again before applying" => ("Настройки изменились; повторите просмотр перед применением", "Ustawienia zmieniły się; sprawdź je ponownie przed zastosowaniem"),
        "Portable settings applied" => ("Переносимые настройки применены", "Zastosowano przenośne ustawienia"),
        "Review imported settings" => ("Просмотреть импортируемые настройки", "Sprawdź importowane ustawienia"),
        "Discard the imported file" => ("Отменить импорт файла", "Odrzuć importowany plik"),
        "No portable settings would change" => ("Настройки не изменятся", "Żadne przenośne ustawienia nie ulegną zmianie"),
        "After import" => ("После импорта", "Po imporcie"),
        "Not enabled on this PC" => ("Не включаются на этом ПК", "Nie zostaną włączone na tym komputerze"),
        "Apply reviewed portable settings" => ("Применить проверенные настройки", "Zastosuj sprawdzone przenośne ustawienia"),
        "Existing pins, devices, accounts and local layouts are kept." => ("Закрепления, устройства, аккаунты и локальные расположения сохраняются.", "Przypięcia, urządzenia, konta i lokalne układy pozostają bez zmian."),
        "Restore previous portable settings" => ("Восстановить предыдущие настройки", "Przywróć poprzednie przenośne ustawienia"),
        "Previous session not changed" => ("Предыдущий сеанс не изменён", "Poprzednia sesja bez zmian"),
        "Could not safely read or save the previous session. Try again later." => ("Не удалось безопасно прочитать или сохранить предыдущий сеанс. Повторите попытку позже.", "Nie udało się bezpiecznie odczytać ani zapisać poprzedniej sesji. Spróbuj ponownie później."),
        "Busiest reported GPU engine" => ("Самый загруженный доступный движок GPU", "Najbardziej obciążony raportowany silnik GPU"),
        "Reported dedicated GPU memory" => ("Доступные данные выделенной памяти GPU", "Raportowana dedykowana pamięć GPU"),
        "Reported memory instance" => ("Доступный экземпляр памяти", "Raportowana instancja pamięci"),
        "Unique matching model only" => ("Только одна совпадающая модель", "Tylko unikatowy zgodny model"),
        "Choose Automatic, then the model again to reselect" => ("Для повторного выбора включите Автоматически, затем выберите модель", "Aby wybrać ponownie, wybierz Automatycznie, a następnie model"),
        "Graphics card" => ("Видеокарта", "Karta graficzna"),
        "GPU data unavailable" => ("Данные видеокарты недоступны", "Brak danych karty graficznej"),
        "Dedicated GPU memory" => ("Память видеокарты", "Pamięć dedykowana GPU"),
        "Shared GPU memory" => ("Общая память GPU", "Pamięć współdzielona GPU"),
        "On the graphics card island" => ("На островке видеокарты", "Na wyspie karty graficznej"),
        "Card to show" => ("Показывать видеокарту", "Karta do pokazania"),
        "Load" => ("Нагрузка", "Obciążenie"),
        "Show the graphics card island on a display to list adapters." => ("Покажите островок видеокарты на одном из экранов.", "Pokaż wyspę karty graficznej na ekranie, aby wyświetlić karty."),
        "Selected graphics card unavailable" => ("Выбранная видеокарта недоступна", "Wybrana karta graficzna jest niedostępna"),

        "Last known value" => ("Последнее значение", "Ostatni odczyt"),
        "Last known" => ("Последнее", "Ostatnie znane"),
        "Last known track" => ("Последний известный трек", "Ostatni znany utwór"),
        "Last known position" => ("Последняя известная позиция", "Ostatnia znana pozycja"),
        "Estimated position between player updates" => ("Расчётное время между обновлениями плеера", "Szacowana pozycja między aktualizacjami odtwarzacza"),
        "Spotify denied volume (HTTP 403)" => ("Spotify отклонил изменение громкости (HTTP 403)", "Spotify odmówił zmiany głośności (HTTP 403)"),
        "Spotify Connect refused volume changes (HTTP 403)." => ("Spotify Connect отклонил изменение громкости (HTTP 403).", "Spotify Connect odmówił zmiany głośności (HTTP 403)."),
        "Spotify accepted the volume request but readback was rate limited." => ("Spotify принял команду, но временно ограничил чтение громкости.", "Spotify przyjął zmianę głośności, ale tymczasowo ograniczył odczyt."),
        "Sending to Spotify…" => ("Отправка команды Spotify…", "Wysyłanie polecenia Spotify…"),
        "Spotify command expired. Try again." => ("Команда Spotify устарела. Повторите попытку.", "Polecenie Spotify wygasło. Spróbuj ponownie."),
        "Playback changed. Try again." => ("Воспроизведение изменилось. Повторите попытку.", "Odtwarzanie się zmieniło. Spróbuj ponownie."),
        "Lock bar layout" => ("Заблокировать расположение панели", "Zablokuj układ paska"),
        "The earlier version does not support the layout lock." => ("Предыдущая версия не поддерживает блокировку расположения панели.", "Wcześniejsza wersja nie obsługuje blokady układu paska."),
        "Prevent dragging apps, widgets, panels and tray items. Menus and Settings still work." => ("Защита от перетаскивания приложений, виджетов, панелей и значков трея. Меню и настройки остаются доступны.", "Zapobiega przeciąganiu aplikacji, widżetów, paneli i ikon zasobnika. Menu i ustawienia pozostają dostępne."),
        "Lock key indicator"=>("Индикатор клавиш блокировки","Wskaźnik klawiszy blokady"),
        "Marks under open apps"=>("Индикаторы открытых приложений","Wskaźniki otwartych aplikacji"),
        "Window attention stays visible"=>("Сигналы внимания остаются видимыми","Wyróżnienia okien nadal są widoczne"),
        "Dots"=>("Точки","Kropki"),
        "Lines"=>("Линии","Linie"),
        "Glow at the screen edge"=>("Свечение у края экрана","Poświata przy krawędzi ekranu"),
        "Only the animation; the hidden bar still opens"=>("Только анимация; скрытая панель по-прежнему открывается","Tylko animacja; ukryty pasek nadal się otwiera"),
        "Keyboard language hint"=>("Подсказка о смене языка","Wskazówka zmiany języka"),
        "Show a measured language change only on the visible pill"=>("Показывать смену языка только на видимом виджете","Pokazuj potwierdzoną zmianę języka tylko na widocznej pigułce"),
        "Briefly show Caps Lock or Num Lock on the visible pill"=>("Кратко показывать Caps Lock или Num Lock в видимой панели плеера","Krótko pokazuj Caps Lock lub Num Lock na widocznym panelu odtwarzacza"),
        "The earlier version uses the original Quick tile order." => ("В предыдущей версии используется исходный порядок быстрых кнопок.", "Wcześniejsza wersja używa pierwotnej kolejności szybkich kafelków."),
        "Quick tile order" => ("Порядок быстрых кнопок", "Kolejność szybkich kafelków"),
        "Reorder the eight shortcuts without moving sound, network or sliders" => ("Переставить восемь кнопок, сохранив сеть, звук и ползунки на месте", "Zmień kolejność ośmiu skrótów bez przesuwania dźwięku, sieci ani suwaków"),
        "Show slider percentages" => ("Проценты на ползунках", "Pokazuj procenty suwaków"),
        "Show battery saver status" => ("Показывать состояние энергосбережения", "Pokazuj stan oszczędzania energii"),
        "Only in the Power panel; read-only" => ("Только в панели питания, без переключателя", "Tylko w panelu zasilania; bez przełącznika"),
        "Battery saver on" => ("Энергосбережение включено", "Oszczędzanie energii włączone"),
        "Battery saver off" => ("Энергосбережение выключено", "Oszczędzanie energii wyłączone"),
        "Brightness and volume in Quick settings" => ("Яркость и громкость в быстрых настройках", "Jasność i głośność w szybkich ustawieniach"),
        "Date format" => ("Формат даты", "Format daty"),
        "Only next to the bar clock" => ("Только рядом с часами на панели", "Tylko obok zegara na pasku"),
        "Choose each panel's leading, centre or trailing anchor" => ("Выберите начало, центр или конец панели на каждом экране", "Wybierz początkowe, środkowe lub końcowe położenie każdego panelu"),
        "Side placement does not fit every configured panel. The horizontal bar is kept; adjust the layout or placement to retry." => ("Боковая панель не вмещает все выбранные элементы. Сохранено горизонтальное размещение; измените параметры панели или её положение.", "Boczny pasek nie mieści wszystkich ustawionych elementów. Pozostawiono układ poziomy; zmień układ lub położenie, aby spróbować ponownie."),
        "Moves the bar away from its selected edge" => ("Отступ панели от выбранного края экрана", "Odsuwa pasek od wybranej krawędzi"),
        "Native numerals on bar clock" => ("Региональные цифры на часах панели", "Cyfry regionalne na zegarze paska"),
        "Uses native Windows digits for Bengali, Hindi and Thai when enabled in Windows." => ("Использует цифры Windows для бенгальского, хинди и тайского при включённом региональном формате.", "Używa cyfr Windows dla bengalskiego, hindi i tajskiego, jeśli włączono je w Windows."),
        "Weekday + day" => ("День недели и число", "Dzień tygodnia i numer"),
        "Windows date" => ("Дата Windows", "Data Windows"),
        "Weekday + date" => ("День недели и дата", "Dzień tygodnia i data"),
        "Hide date" => ("Скрыть дату", "Ukryj datę"),
        "Suggest profiles by display layout"=>("Предлагать профили по конфигурации экранов","Sugeruj profile według układu ekranów"),
        "Applies the saved shared layout. Individual display settings stay."=>("Применяется общий сохранённый вид. Настройки отдельных экранов сохраняются.","Stosuje zapisany wspólny układ. Ustawienia poszczególnych ekranów pozostają."),
        "Preview only. Never applies automatically."=>("Только предложение. Без автоматического применения.","Tylko podgląd. Nigdy nie stosuje automatycznie."),
        "Current layout kept until displays change"=>("Текущая конфигурация сохранится до изменения экранов","Bieżący układ pozostanie do zmiany ekranów"),
        "Suggested panel profile"=>("Предлагаемый профиль панелей","Sugerowany profil paneli"),
        "Keep current layout"=>("Оставить текущую конфигурацию","Zachowaj bieżący układ"),
        "Until displays change"=>("До изменения экранов","Do zmiany ekranów"),
        "Dismiss"=>("Скрыть","Odrzuć"),
        "Linked profile changed or was removed. Bind it again."=>("Связанный профиль изменён или удалён. Привяжите его заново.","Powiązany profil zmieniono lub usunięto. Powiąż ponownie."),
        "Saved profile cannot be previewed safely. Save it again."=>("Не удалось безопасно проверить профиль. Сохраните его заново.","Nie można bezpiecznie sprawdzić profilu. Zapisz go ponownie."),
        "Waiting for a complete display layout"=>("Ожидание полной конфигурации экранов","Oczekiwanie na pełny układ ekranów"),
        "Display layout rules"=>("Правила конфигураций экранов","Reguły układu ekranów"),
        "Bind an existing panel profile to the connected displays"=>("Привяжите сохранённый профиль панелей к подключённым экранам","Powiąż zapisany profil paneli z podłączonymi ekranami"),
        "Connected displays"=>("Подключённые экраны","Podłączone ekrany"),
        "Save a panel profile first"=>("Сначала сохраните профиль панелей","Najpierw zapisz profil paneli"),
        "Remove a display rule before adding another"=>("Удалите правило экранов перед добавлением нового","Usuń regułę ekranów przed dodaniem następnej"),
        "Suggest on this exact display layout"=>("Предлагать при этой точной конфигурации экранов","Sugeruj dla tego dokładnego układu ekranów"),
        "Bind"=>("Привязать","Powiąż"),
        "Search for another saved profile to bind it"=>("Найдите другой сохранённый профиль через поиск","Wyszukaj inny zapisany profil do powiązania"),
        "panels"=>("панелей","paneli"),

        "Merge panels" => ("Объединить панели", "Połącz panele"),
        "Group background panels without dragging" => ("Группировка фоновых панелей без перетаскивания", "Grupuj panele aplikacji w tle bez przeciągania"),
        "Panel" => ("Панель", "Panel"),
        "items" => ("элем.", "elem."),
        "Control" => ("Индикатор", "Element sterujący"),
        "Hidden item" => ("Скрытый элемент", "Ukryty element"),
        "Unavailable item" => ("Недоступный элемент", "Niedostępny element"),
        "Undo last panel merge" => ("Отменить последнее объединение панелей", "Cofnij ostatnie łączenie paneli"),
        "Select the source panel" => ("Выберите исходную панель", "Wybierz panel źródłowy"),
        "Source panel" => ("Исходная панель", "Panel źródłowy"),
        "The source panel disappears. Items are appended to the destination; its position and visibility are kept." => ("Исходная панель исчезнет. Элементы добавятся в конец выбранной панели, её положение и видимость сохранятся.", "Panel źródłowy zniknie. Elementy dołączą do końca panelu docelowego, zachowując jego położenie i widoczność."),
        "Merge" => ("Объединить", "Połącz"),
        "Panel limit is 12 items" => ("В панели может быть не более 12 элементов", "Limit panelu to 12 elementów"),
        "Different display visibility; match it before merging" => ("Разная видимость на мониторах. Сначала выровняйте настройки.", "Różna widoczność na ekranach; wyrównaj ustawienia przed połączeniem."),
        "A tray item is already assigned to another panel" => ("Значок трея уже связан с другой панелью", "Ikona zasobnika jest już przypisana do innego panelu"),
        "Panel changed; select it again" => ("Панель изменилась, выберите её заново", "Panel został zmieniony; wybierz go ponownie"),
        "Share theme and colours" => ("Поделиться темой и цветами", "Udostępnij motyw i kolory"),
        "Appearance only; keeps your local font and layout" => ("Только внешний вид, без изменения шрифта и расположения", "Tylko wygląd; zachowuje lokalną czcionkę i układ"),
        "Copy theme code" => ("Копировать код темы", "Kopiuj kod motywu"),
        "Import theme or palette" => ("Импорт темы или палитры", "Importuj motyw lub paletę"),
        "Opacity" => ("Непрозрачность", "Krycie"),
        "Compact" => ("Компактный вид", "Widok kompaktowy"),
        "Marquee" => ("Бегущая строка", "Przewijanie tekstu"),
        "Theme preview" => ("Предпросмотр темы", "Podgląd motywu"),
        "Check the theme or palette code" => ("Проверьте код темы или палитры", "Sprawdź kod motywu lub palety"),
        "Restore previous theme" => ("Вернуть прежнюю тему", "Przywróć poprzedni motyw"),
        "Theme code copied" => ("Код темы скопирован", "Skopiowano kod motywu"),
        "Could not copy theme code" => ("Не удалось скопировать код темы", "Nie udało się skopiować kodu motywu"),
        "Recorded usage, account unverified"=>("История лимитов, аккаунт не подтверждён","Historia limitów, konto niepotwierdzone"),
        "Recorded used"=>("Использовано по записи","Zużycie w zapisie"),
        "Include local usage history"=>("Учитывать локальную историю лимитов","Uwzględnij lokalną historię limitów"),
        "Messengers"=>("Мессенджеры","Komunikatory"),
        "App activity"=>("Активность приложений","Aktywność aplikacji"),
        "Show a hint when a chat app flashes its taskbar icon without a Windows banner"=>("Сообщать о мигании значка мессенджера, если нет баннера Windows","Sygnalizuj miganie ikony komunikatora bez banera Windows"),
        "For message previews, enable Windows notifications in the messenger. App only hides the sender, picture and text in Smooth."=>("Для просмотра текста включите системные уведомления в мессенджере. В режиме «Значок» Smooth скрывает имя отправителя, фото и текст.","Włącz powiadomienia Windows w komunikatorze. Tryb „Ikona” ukrywa nadawcę, zdjęcie i tekst w Smooth."),
        "Drag status controls to reorder them. Drag an ordinary control to another panel to group it."=>
            ("Перетаскивайте элементы, чтобы менять их порядок. Обычный элемент можно перенести на другую панель.",
             "Przeciągnij elementy stanu, aby zmienić ich kolejność. Zwykły element możesz przenieść na inny panel."),
        "Left"=>("Слева","Lewo"),
        "Centre"=>("По центру","Środek"),
        "Right"=>("Справа","Prawo"),
        "Panel anchors by display"=>("Положение панелей по экранам","Położenie paneli według ekranu"),
        "Choose each panel's left, centre or right anchor"=>("Расположите панель слева, по центру или справа","Ustaw panel po lewej, na środku lub po prawej"),
        "Panel anchor"=>("Положение панели","Położenie panelu"),
        "Full panels are needed to edit saved anchors"=>("Для изменения положения включите полные панели","Włącz pełne panele, aby zmienić zapisane położenie"),
        "Separate Status order"=>("Отдельный порядок индикаторов","Oddzielna kolejność stanu"),
        "This display only"=>("Только этот экран","Tylko ten ekran"),
        "Shared displays"=>("Общий порядок экранов","Wspólna kolejność ekranów"),
        "Display layout is changing"=>("Конфигурация экранов меняется","Układ ekranów się zmienia"),
        "Status order"=>("Порядок индикаторов","Kolejność stanu"),
        "Choose a widget, then move it left or right"=>("Выберите индикатор и переместите его влево или вправо","Wybierz element i przesuń go w lewo lub w prawo"),
        "Move selected widget"=>("Переместить выбранный индикатор","Przesuń wybrany element"),
        "Move earlier"=>("Влево","W lewo"),
        "Move later"=>("Вправо","W prawo"),
        "Select a widget"=>("Выберите индикатор","Wybierz element"),
        "Selected"=>("Выбран","Wybrano"),
        "More messengers"=>("Другие мессенджеры","Inne komunikatory"),
        "App only"=>("Значок","Ikona"),
        "Message"=>("Текст","Tekst"),
        "Open player"=>("Открыть проигрыватель","Otwórz odtwarzacz"),
        "New activity"=>("Новая активность","Nowa aktywność"),
        "Spotify Connect"=>("Spotify Connect","Spotify Connect"),
        "Discord microphone"=>("Микрофон Discord","Mikrofon Discord"),
        "Discord widget"=>("Виджет Discord","Widżet Discord"),
        "Discord controls unavailable"=>("Discord не отвечает","Discord nie odpowiada"),
        "Voice controls"=>("Управление голосом","Sterowanie głosem"),
        "Microphone button"=>("Кнопка микрофона","Przycisk mikrofonu"),
        "Headphones button"=>("Кнопка наушников","Przycisk słuchawek"),
        "In calls"=>("В звонке","W rozmowie"),
        "On hover"=>("При наведении","Po najechaniu"),
        "Widget"=>("Виджет","Widżet"),
        "Deafen"=>("Отключить звук","Wycisz dźwięk"),
        "Undeafen"=>("Включить звук","Włącz dźwięk"),
        "Unmuted"=>("Включён","Włączony"),
        "Muted"=>("Выключен","Wyciszony"),
        "Mute microphone"=>("Выключить микрофон","Wycisz mikrofon"),
        "Unmute microphone"=>("Включить микрофон","Włącz mikrofon"),
        "Open event website"=>("Открыть сайт события","Otwórz witrynę wydarzenia"),
        "Calendar reminders"=>("Напоминания календаря","Przypomnienia kalendarza"),
        "Event notifications"=>("Уведомления о событиях","Powiadomienia o wydarzeniach"),
        "Show a reminder when an event begins"=>("Напоминать, когда событие начинается","Przypominaj o rozpoczęciu wydarzenia"),
        "Before the event"=>("До события","Przed wydarzeniem"),
        "Longer reminders"=>("Заранее","Z większym wyprzedzeniem"),
        "Custom reminder"=>("Свой интервал","Własny odstęp"),
        "Enter 1–10080 minutes and press Enter"=>("Введите от 1 до 10 080 минут и нажмите Enter","Wpisz od 1 do 10080 minut i naciśnij Enter"),
        "Minutes"=>("Минуты","Minuty"),
        "Remove an interval before adding another."=>("Удалите один интервал, прежде чем добавить новый.","Usuń jeden odstęp, zanim dodasz następny."),
        "Invalid reminder time"=>("Неверный интервал","Nieprawidłowy odstęp"),
        "Enter a whole number from 1 to 10080 minutes."=>("Введите целое число от 1 до 10 080 минут.","Podaj całkowitą liczbę minut od 1 do 10080."),
        "Too many reminders"=>("Слишком много напоминаний","Zbyt wiele przypomnień"),
        "Event started"=>("Событие началось","Wydarzenie się rozpoczęło"),
        "Starts in {}"=>("Начнётся через {}","Rozpocznie się za {}"),
        "Open calendar"=>("Открыть календарь","Otwórz kalendarz"),
        "d"=>("д","d"),
        "Reminder sent {} before start"=>("Напоминание за {} до начала","Wysłano przypomnienie {} przed rozpoczęciem"),
        "Calendar notifications"=>("Уведомления над календарём","Powiadomienia nad kalendarzem"),
        "Week view"=>("Показать неделю","Widok tygodnia"),
        "No audio session"=>("Нет сеанса звука","Brak sesji audio"),
        "Scroll for app volume"=>("Громкость приложения колёсиком","Głośność aplikacji kółkiem"),
        "Panel animation"=>("Анимация панелей","Animacja paneli"),
        "Panel shortcuts in games"=>("Сочетания клавиш для панелей в играх","Skróty paneli w grach"),
        "Hide the idle bar during fullscreen games"=>("Скрывать неактивную панель в полноэкранных играх","Ukrywaj nieaktywny pasek w grach pełnoekranowych"),
        "Keep Windows key shortcuts available when Smooth replaces the taskbar"=>("Сочетания с Win работают, когда Smooth заменяет панель задач","Skróty Win działają, gdy Smooth zastępuje pasek zadań"),
        "Hide login codes"=>("Скрывать коды входа","Ukryj kody logowania"),
        "Show ****** in Smooth and copy the full code"=>("Показывать ****** в Smooth и копировать код целиком","Pokazuj ****** w Smooth i kopiuj pełny kod"),
        "Incoming call"=>("Входящий звонок","Połączenie przychodzące"),
        "Show update tips"=>("Показывать обзор обновлений","Pokazuj nowości"),
        "Choose how many rows to show"=>("Выберите количество строк","Wybierz liczbę wierszy"),
        "Mute and deafen from the bar"=>("Микрофон и наушники на панели","Mikrofon i słuchawki na pasku"),
        "Stop update tips"=>("Больше не показывать обзор","Nie pokazuj ponownie"),
        "Offer to reopen apps"=>("Предлагать восстановить приложения","Proponuj wznowienie aplikacji"),
        "Ask after signing in"=>("После входа в Windows","Po zalogowaniu"),
        "Pick up where you left off?"=>("Вернуться к открытым приложениям?","Wrócić do otwartych aplikacji?"),
        "Reopening apps"=>("Открываю приложения","Otwieranie aplikacji"),
        "Everything is back"=>("Все приложения открыты","Wszystko otwarte"),
        "Some apps did not open"=>("Часть приложений не открылась","Nie otwarto wszystkich aplikacji"),
        "Switch to Dev"=>("Перейти на Dev","Przełącz na Dev"),
        "Restart with the local development build"=>("Перезапустить с локальной сборкой разработчика","Uruchom lokalną wersję deweloperską"),
        "Clear notifications"=>("Очистить уведомления","Wyczyść powiadomienia"),
        "Bold"=>("Жирный","Pogrubienie"),
        "Italic"=>("Курсив","Kursywa"),
        "Clear formatting"=>("Убрать оформление","Wyczyść formatowanie"),
        "Text colour"=>("Цвет текста","Kolor tekstu"),
        "New note"=>("Новая заметка","Nowa notatka"),
        "New notebook"=>("Новый блокнот","Nowy notes"),
        "Local notes"=>("Локальные заметки","Notatki lokalne"),
        "Move note to .trash?"=>("Переместить в .trash?","Przenieść do .trash?"),
        "Folder name"=>("Имя папки","Nazwa folderu"),
        "Folder colour"=>("Цвет папки","Kolor folderu"),
        "Search every note"=>("Поиск по заметкам","Szukaj w notatkach"),
        "Checklist"=>("Чеклист","Lista zadań"),
        "Remind me"=>("Напомнить","Przypomnij"),
        "Title"=>("Название","Tytuł"),
        "Resize"=>("Изменить размер","Zmień rozmiar"),
        "Saving…"=>("Сохранение…","Zapisywanie…"),
        "Saved"=>("Сохранено","Zapisano"),
        "Cannot read notes"=>("Не удалось прочитать заметки","Nie można odczytać folderu"),
        "Check the note name and size"=>("Проверьте имя и размер заметки","Sprawdź nazwę i rozmiar notatki"),
        "Changed elsewhere. Copy your edits before reloading."=>("Есть внешние правки. Скопируйте свой текст перед перезагрузкой.","Zmiany zewnętrzne. Skopiuj tekst przed odświeżeniem."),
        "Name already in use"=>("Это имя занято","Nazwa jest zajęta"),
        "Cannot save note"=>("Не удалось сохранить заметку","Nie można zapisać notatki"),
        "Cannot rename note"=>("Не удалось переименовать заметку","Nie można zmienić nazwy"),
        "Cannot save settings"=>("Не удалось сохранить настройки","Nie można zapisać ustawień"),
        "Cannot move note to trash"=>("Не удалось удалить заметку","Nie można usunąć notatki"),
        "Check the folder name"=>("Проверьте имя папки","Sprawdź nazwę folderu"),
        "Choose a future time"=>("Выберите время в будущем","Wybierz przyszłą godzinę"),
        "Reminder added"=>("Напоминание добавлено","Dodano przypomnienie"),
        "Reload"=>("Обновить","Odśwież"),
        "Yesterday"=>("Вчера","Wczoraj"),
        "Now"=>("Сейчас","Teraz"),
        "Notes"=>("Заметки","Notatki"),
        "Yes"=>("Да","Tak"),
        "No"=>("Нет","Nie"),
        "Discord status dot"=>("Индикатор Discord","Wskaźnik Discord"),
        "Refresh tray icons"=>("Обновить значки трея","Odśwież ikony"),
        "Temperature only"=>("Только температура","Tylko temperatura"),
        "Floating buttons"=>("Кнопки панели","Przyciski paska"),
        "Size and spacing"=>("Размер и отступы","Rozmiar i odstępy"),
        "Blue hour"=>("Сумерки","Zmierzch"),
        "Snow"=>("Снег","Śnieg"),
        "Smoke"=>("Дым","Dym"),
        "Iris"=>("Ирис","Irys"),
        "Apricot"=>("Абрикос","Morela"),
        "Lagoon"=>("Лагуна","Laguna"),
        "Frosting"=>("Матовость","Szron"),
        "Edge fade"=>("Плавный край","Wygaszenie krawędzi"),
        "Blur"=>("Размытие","Rozmycie"),
        "Show link as QR code"=>("Показать QR-код ссылки","Pokaż kod QR odnośnika"),
        "Hide QR code"=>("Скрыть QR-код","Ukryj kod QR"),
        "Not enough room for a readable QR code"=>("Мало места для читаемого QR-кода","Za mało miejsca na czytelny kod QR"),
        "Timer presets"=>("Пресеты таймера","Ustawienia minutnika"),
        "Presets"=>("Пресеты","Ustawienia"),
        "Choose the quick timers shown in Home"=>("Выберите быстрые таймеры для панели Home","Wybierz szybkie minutniki w panelu głównym"),
        "Add timer preset"=>("Добавить пресет таймера","Dodaj ustawienie minutnika"),
        "Enter 1–1440 minutes and press Enter"=>("Введите 1–1440 минут и нажмите Enter","Wpisz 1–1440 minut i naciśnij Enter"),
        "Invalid timer preset"=>("Неверная длительность таймера","Nieprawidłowy czas minutnika"),
        "Enter a whole number from 1 to 1440 minutes."=>("Введите целое число от 1 до 1440 минут.","Wpisz całkowitą liczbę minut od 1 do 1440."),
        "Could not add timer preset"=>("Не удалось добавить пресет","Nie udało się dodać ustawienia minutnika"),
        "Use a unique duration and at most 16 presets."=>("Выберите уникальную длительность. Максимум 16 пресетов.","Wybierz unikalny czas. Maksymalnie 16 ustawień."),
        "Timer presets changed"=>("Пресеты таймера изменились","Ustawienia minutnika uległy zmianie"),
        "Idle pill"=>("Панель в ожидании","Panel w spoczynku"),
        "Only when there is no music, timer, reminder or other activity"=>("Только когда нет музыки, таймера, напоминаний или других событий","Tylko bez muzyki, minutnika, przypomnień i innych aktywności"),
        "Greeting + year progress"=>("Приветствие и ход года","Powitanie i postęp roku"),
        "Greeting"=>("Приветствие","Powitanie"),
        "Custom text"=>("Свой текст","Własny tekst"),
        "Only a dot"=>("Только точка","Tylko kropka"),
        "Blank (keep space)"=>("Пустая (сохранить место)","Pusta (zachowaj miejsce)"),
        "Custom idle text"=>("Свой текст ожидания","Własny tekst spoczynkowy"),
        "Up to 64 characters; empty uses greeting"=>("До 64 символов; пустая строка — приветствие","Do 64 znaków; puste pole oznacza powitanie"),
        "Enter a short line"=>("Введите короткую строку","Wpisz krótki wiersz"),
        "Weather unavailable"=>("Погода недоступна","Pogoda niedostępna"),
        "Song progress"=>("Прогресс трека","Postęp utworu"),
        "A thin line on the music pill"=>("Тонкая полоска в музыкальной панели","Cienki pasek w panelu muzyki"),
        "Native media on hover"=>("Управление медиа при наведении","Sterowanie multimediami po najechaniu"),
        "Previous, play/pause and next on the music pill (except Spotify)"=>("Назад, воспроизведение/пауза и вперёд в музыкальной панели (кроме Spotify)","Poprzedni, odtwórz/wstrzymaj i następny na panelu muzyki (z wyjątkiem Spotify)"),
        "Up for {}"=>("В работе {}","Uruchomiony od {}"),
        "Show upcoming hours"=>("Показать ближайшие часы","Pokaż najbliższe godziny"),
        "Show hourly forecast"=>("Показать почасовой прогноз","Pokaż prognozę godzinową"),
        "7-day forecast"=>("Прогноз на 7 дней","Prognoza na 7 dni"),
        "Weather overview"=>("Обзор погоды","Przegląd pogody"),
        "Rain chance"=>("Вероятность осадков","Szansa opadów"),
        "Max UV index"=>("Макс. УФ-индекс","Maks. indeks UV"),
        "Sunrise"=>("Восход","Wschód słońca"),
        "Sunset"=>("Закат","Zachód słońca"),
        "Spotify playback authorization failed (HTTP 401)"=>("Не удалось подтвердить доступ к плееру Spotify (HTTP 401)","Błąd autoryzacji odtwarzacza Spotify (HTTP 401)"),
        "Spotify playback access denied (HTTP 403)"=>("Spotify не разрешил доступ к плееру (HTTP 403)","Brak dostępu do odtwarzacza Spotify (HTTP 403)"),
        "Spotify Desktop queue unavailable"=>("Очередь Spotify Desktop недоступна","Kolejka Spotify Desktop jest niedostępna"),
        "Spotify Desktop changed. Refresh and try again."=>("Окно Spotify Desktop изменилось. Обновите и попробуйте снова.","Okno Spotify Desktop zmieniło się. Odśwież i spróbuj ponownie."),
        "Spotify Desktop accepted the action; refresh to see the result."=>("Spotify Desktop принял команду. Обновите, чтобы увидеть результат.","Spotify Desktop przyjął polecenie. Odśwież, aby zobaczyć wynik."),
        "Spotify Desktop did not confirm the action."=>("Spotify Desktop не подтвердил действие.","Spotify Desktop nie potwierdził działania."),
        "Spotify player temporarily unavailable"=>("Плеер Spotify временно недоступен","Odtwarzacz Spotify chwilowo niedostępny"),
        "Spotify library authorization failed (HTTP 401)"=>("Не удалось подтвердить доступ к библиотеке Spotify (HTTP 401)","Błąd autoryzacji biblioteki Spotify (HTTP 401)"),
        "Spotify library access denied (HTTP 403)"=>("Spotify не разрешил доступ к библиотеке (HTTP 403)","Brak dostępu do biblioteki Spotify (HTTP 403)"),
        "Spotify queue authorization failed (HTTP 401)"=>("Не удалось подтвердить доступ к очереди Spotify (HTTP 401)","Błąd autoryzacji kolejki Spotify (HTTP 401)"),
        "Spotify queue or history access denied (HTTP 403)"=>("Spotify не разрешил доступ к очереди или истории (HTTP 403)","Brak dostępu do kolejki lub historii Spotify (HTTP 403)"),
        "Choose a local calendar file"=>("Выберите локальный файл календаря","Wybierz lokalny plik kalendarza"),
        "Could not preview the local calendar"=>("Не удалось открыть календарь для просмотра","Nie można wyświetlić lokalnego kalendarza"),
        "Choose a complete .ics file on a local disk."=>("Выберите полный файл .ics на локальном диске.","Wybierz kompletny plik .ics na dysku lokalnym."),
        "Local calendar file"=>("Локальный файл календаря","Lokalny plik kalendarza"),
        "Preview an .ics file for this session, without reminders"=>("Показать события из .ics до выхода, без напоминаний","Pokaż plik .ics w tej sesji bez przypomnień"),
        "Local calendar preview"=>("Просмотр локального календаря","Podgląd lokalnego kalendarza"),
        "This session only"=>("Только до выхода","Tylko w tej sesji"),
        "Read text in picture"=>("Распознать текст","Odczytaj tekst z obrazu"),
        "Hide recognized text"=>("Скрыть распознанный текст","Ukryj rozpoznany tekst"),
        "Copy recognized text"=>("Копировать распознанный текст","Kopiuj rozpoznany tekst"),
        "Reading text on this PC…"=>("Распознавание на этом ПК…","Odczytywanie tekstu na tym komputerze…"),
        "Preview · Copy recognized text"=>("Предпросмотр · Копировать текст","Podgląd · Kopiuj tekst"),
        "No text was found"=>("Текст не найден","Nie znaleziono tekstu"),
        "Possible authentication text was not shown"=>("Возможные данные входа скрыты","Dane uwierzytelniające mogły zostać ukryte"),
        "The recognized text is too long"=>("Распознанный текст слишком длинный","Rozpoznany tekst jest za długi"),
        "Text recognition is unavailable for this picture"=>("Распознавание этого изображения недоступно","Rozpoznawanie tekstu z tego obrazu jest niedostępne"),
        "Stopwatch"=>("Секундомер","Stoper"),
        "Add 5 minutes"=>("Добавить 5 минут","Dodaj 5 minut"),
        "System palette"=>("Палитра системы","Barwy systemu"),
        "Ink and blue"=>("Ночной синий","Atrament i błękit"),
        "Warm white"=>("Тёплый белый","Ciepła biel"),
        "Carbon grey"=>("Угольный серый","Grafitowa szarość"),
        "Cool white"=>("Холодный белый","Chłodna biel"),
        "Cocoa and sand"=>("Кофе и песок","Kakao i piasek"),
        "Ivory and sage"=>("Лён и шалфей","Len i szałwia"),
        "Deep teal"=>("Морская глубина","Ciemny turkus"),
        "Dark lavender"=>("Тёмная лаванда","Ciemna lawenda"),
        "Pale blue"=>("Светлый лёд","Jasny błękit"),
        "Frosted navy"=>("Синий иней","Granat i szron"),
        "Milky glass"=>("Молочное стекло","Mleczne szkło"),
        "Soft charcoal fade"=>("Дымчатый переход","Grafitowa mgła"),
        "Violet mist"=>("Сиреневая дымка","Fioletowa mgła"),
        "Warm satin"=>("Тёплый сатин","Ciepła satyna"),
        "Sea-glass fade"=>("Морская дымка","Morska mgła"),
        "Windows shortcuts"=>("Сочетания Windows","Skróty systemu Windows"),
        "Synced"=>("Синхронизировано","Zsynchronizowano"),
        "Using saved calendar"=>("Используется сохранённая копия","Używana jest zapisana kopia"),
        "Could not refresh calendar"=>("Не удалось обновить календарь","Nie udało się odświeżyć kalendarza"),
        "Panel shortcuts"=>("Сочетания панелей","Skróty paneli"),
        "Choosing an occupied key swaps both actions. Win+Q follows Win+S."=>("Если клавиша занята, действия поменяются местами. Win+Q повторяет Win+S.","Wybranie zajętego klawisza zamienia akcje. Win+Q działa tak jak Win+S."),
        "Win+G replaces Xbox Game Bar"=>("Win+G заменяет вызов Xbox Game Bar","Win+G zastępuje Xbox Game Bar"),
        "Click a shortcut and press Ctrl+Shift with a letter, number or F1–F12. Esc cancels."=>("Нажмите на поле и зажмите Ctrl+Shift с буквой, цифрой или F1–F12. Esc отменяет ввод.","Kliknij pole i naciśnij Ctrl+Shift z literą, cyfrą lub F1–F12. Esc anuluje."),
        "Extra shortcuts"=>("Дополнительные сочетания клавиш","Dodatkowe skróty klawiszowe"),
        "Type Ctrl+Shift+K, for example, and press Enter. Use a letter, digit or F1–F12; empty clears."=>(
            "Введите, например, Ctrl+Shift+K и нажмите Enter. Допустимы буква, цифра или F1–F12; пустое поле удаляет сочетание.",
            "Wpisz np. Ctrl+Shift+K i naciśnij Enter. Użyj litery, cyfry lub F1–F12; puste pole usuwa skrót."),
        "These are additional local shortcuts. Windows defaults stay separate; unavailable in fullscreen or elevated apps."=>(
            "Это дополнительные локальные сочетания. Стандартные сочетания Windows сохраняются; в полноэкранных приложениях и приложениях с правами администратора они недоступны.",
            "To dodatkowe lokalne skróty. Domyślne skróty Windows pozostają osobne; niedostępne w trybie pełnoekranowym i aplikacjach z uprawnieniami administratora."),
        "An extra shortcut takes precedence over the same combination in ordinary apps. Clipboard and notification permissions still apply."=>(
            "Дополнительное сочетание имеет приоритет над таким же сочетанием в обычных приложениях. Разрешения для буфера обмена и уведомлений продолжают действовать.",
            "Dodatkowy skrót ma pierwszeństwo przed tą samą kombinacją w zwykłych aplikacjach. Uprawnienia do schowka i powiadomień nadal obowiązują."),
        "Not assigned"=>("Не назначено","Nie przypisano"),
        "Invalid extra shortcut"=>("Недопустимое сочетание","Nieprawidłowy dodatkowy skrót"),
        "Use Ctrl+Shift with a letter, digit or F1–F12."=>("Используйте Ctrl+Shift с буквой, цифрой или F1–F12.","Użyj Ctrl+Shift z literą, cyfrą lub F1–F12."),
        "Shortcut already assigned"=>("Сочетание уже назначено","Skrót jest już przypisany"),
        "Choose a different combination."=>("Выберите другое сочетание.","Wybierz inną kombinację."),
        "Pin devices to show their reported batteries on the bar."=>("Закрепите устройства, чтобы видеть их заряд на панели.","Przypnij urządzenia, aby wyświetlić poziom ich baterii na pasku."),
        "Last known battery level"=>("Последний известный заряд","Ostatni znany poziom baterii"),
        "Reported battery level; accuracy may vary"=>("Заряд по данным устройства; точность может различаться","Poziom baterii podawany przez urządzenie; dokładność może się różnić"),
        "More device batteries"=>("Другие устройства","Więcej baterii urządzeń"),
        "Return to an earlier stable version"=>("Откат к предыдущей стабильной версии","Powrót do wcześniejszej wersji stabilnej"),
        "Checking the published version…"=>("Проверяем опубликованную версию…","Sprawdzanie opublikowanej wersji…"),
        "Smooth will restart and back up your settings. New options may be unavailable."=>("Smooth перезапустится и сохранит копию настроек. Новые параметры могут быть недоступны.","Smooth uruchomi się ponownie i zachowa kopię ustawień. Nowe opcje mogą być niedostępne."),
        "Confirm rollback"=>("Подтвердить откат","Potwierdź powrót"),
        "Check earlier version"=>("Проверить предыдущую версию","Sprawdź wcześniejszą wersję"),
        "A verified stable rollback is not available for this installation."=>("Проверенная стабильная версия для отката недоступна для этой установки.","Brak zweryfikowanej stabilnej wersji dla tej instalacji."),
        "System tools"=>("Системные инструменты","Narzędzia systemowe"),
        "System tools in ordinary windows"=>("Системные инструменты в обычных окнах","Narzędzia systemowe w zwykłych oknach"),
        "File Explorer"=>("Проводник","Eksplorator plików"),
        "Windows PowerShell"=>("Windows PowerShell","Windows PowerShell"),
        "Alt+Tab: only windows on this display"=>("Alt+Tab: только окна этого монитора","Alt+Tab: tylko okna na tym monitorze"),
        "Uses the switcher screen. If it is empty, show all windows."=>("Окна монитора переключателя. Если их нет, показываются все окна.","Okna monitora przełącznika. Jeśli ich nie ma, pokaż wszystkie okna."),
        "The earlier version cannot safely open: {}. No data was changed."=>("Предыдущая версия не может безопасно открыть: {}. Данные не изменены.","Starsza wersja nie może bezpiecznie otworzyć: {}. Dane nie zostały zmienione."),
}

fn translated(c: &Locale, en: &'static str) -> &'static str {
    legacy_table(c.lang).and_then(|t| t.get(en).copied()).or_else(||extra(c.lang,en))
        .or_else(|| c.texts().one.get(en).copied().filter(|v| !v.is_empty()))
        .unwrap_or(en)
}

pub fn tr(en: &'static str) -> &'static str {
    translated(current(), en)
}

/// English labels for displayed text, for Settings lookup only. Use the same
/// precedence as `tr` and retain all keys if translations share a label.
pub(crate) fn english_aliases(shown: &str) -> &'static [&'static str] {
    let c = current();
    if c.lang == Lang::En || shown.is_empty() { return &[]; }
    let texts = c.texts();
    let map = texts.english_aliases.get_or_init(|| {
        let mut map: HashMap<_, Vec<_>> = HashMap::new();
        let supplemental = if matches!(c.lang, Lang::Ru | Lang::Pl) { EXTRA_KEYS } else { &[] };
        for key in texts.one.keys().copied()
            .chain(legacy_table(c.lang).into_iter().flat_map(|t| t.keys().copied()))
            .chain(supplemental.iter().copied())
        {
            let value = translated(c, key);
            if value != key { map.entry(value).or_default().push(key); }
        }
        for names in map.values_mut() {
            names.sort_unstable();
            names.dedup();
        }
        map
    });
    map.get(shown).map_or(&[], Vec::as_slice)
}

/// Does this language have a translated key? New catalogs deliberately fall
/// back to the English key for fork-only strings; never use another language.
pub fn known(lang: Lang, en: &str) -> bool {
    extra(lang,en).is_some() || legacy_table(lang).is_some_and(|t| t.contains_key(en))
        || LOCALES.iter().find(|l| l.lang == lang).is_some_and(|l| l.texts().one.contains_key(en))
}

/// The fork has always accepted English, Polish and Russian input, regardless
/// of the chosen display language. Keep those, plus the active locale and
/// installed keyboard languages. The strict quick-add parser decides context.
pub fn words() -> Vec<&'static Words> {
    let (now, typed) = (active_index(), typed_mask());
    LOCALES.iter().enumerate().filter(|(i, l)|
        matches!(l.lang, Lang::En | Lang::Pl | Lang::Ru) || *i == now || typed >> i & 1 == 1)
        .map(|(_, l)| l.words()).collect()
}

/// Preserve call-site Polish/Russian forms exactly. The new languages use
/// their upstream one|many entries; absent forms use English.
pub fn plural(n: u64, one: &str, many: &str, pl: [&str; 3], ru: [&str; 3]) -> String {
    let c = current();
    match c.lang {
        Lang::Pl => return format!("{n} {}", pl[Rule::Polish.form(n)]),
        Lang::Ru => return format!("{n} {}", ru[Rule::EastSlavic.form(n)]),
        _ => {}
    }
    let form = c.texts().forms.get(format!("{one}|{many}").as_str()).and_then(|f| f.get(c.head().rule.form(n)).copied());
    match form.unwrap_or(if n == 1 { one } else { many }) {
        f if f.contains("{}") => f.replace("{}", &n.to_string()),
        f => format!("{n} {f}"),
    }
}

/// `50%`, or `%50` in Turkish.
pub fn percent(n: impl std::fmt::Display) -> String {
    current().head().percent.replace("{}", &n.to_string())
}
/// A locale may place its half-day text before or after a clock. Established
/// locales use the same default template they had before this import.
pub(crate) fn half_day(after_noon:bool)->&'static str{current().head().half_days[usize::from(after_noon)]}

/// A name from the list of the language, or from English where it has none.
fn name(c: &Locale, of: fn(&Head) -> &Vec<&'static str>, i: usize) -> &'static str {
    of(c.head()).get(i).or_else(|| of(LOCALES[SOURCE].head()).get(i)).copied().unwrap_or_default()
}
pub fn weekday(w: usize) -> &'static str {
    name(current(), |c| &c.days, w % 7)
}
pub fn weekday_short(w: usize) -> &'static str {
    name(current(), |c| &c.days_short, w % 7)
}
pub fn month(m: u8) -> &'static str {
    name(current(), |c| &c.months_nominative, (m.max(1) as usize - 1) % 12)
}
/// `December 2026`. Use a single resolved locale throughout the formatted value.
pub fn month_year(d: crate::date::Date) -> String {
    let c = current();
    let month = name(c, |h| &h.months_nominative, (d.m.max(1) as usize - 1) % 12);
    c.head().month_year.replace("{month}", month).replace("{year}", &d.y.to_string())
}
/// Polish names of days are written small, but not at the beginning of a line.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}
/// `Thursday, December 24` / `czwartek, 24 grudnia`.
pub fn long_date(d: crate::date::Date) -> String {
    let c = current();
    let month = name(c, |h| &h.months, (d.m.max(1) as usize - 1) % 12);
    let day = name(c, |h| &h.days, d.weekday() % 7);
    c.head().long_date.replace("{weekday}", day).replace("{day}", &d.d.to_string()).replace("{month}", month)
}

/// Existing Russian UI intentionally uses a spaced, unambiguous `мин`
/// rather than an upstream one-letter unit. Retain all legacy outputs.
pub(crate) fn duration_units() -> (&'static str, &'static str, &'static str, &'static str) {
    let c = current();
    if c.lang == Lang::Ru { return (" д", " ч", " мин", " с"); }
    let units = &c.head().units;
    (units.first().copied().unwrap_or("d"), units.get(1).copied().unwrap_or("h"),
        units.get(2).copied().unwrap_or("m"), units.get(3).copied().unwrap_or("s"))
}
pub fn span(secs: i64) -> String { crate::date::span(secs) }
pub fn exact(secs: i64) -> String { crate::date::exact(secs) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    #[test]
    fn russian_covers_the_existing_polish_dictionary() {
        let old = legacy_table(Lang::Pl).unwrap();
        assert!(old.len() >= 500);
        let missing: Vec<_> = old.keys().filter(|key| !known(Lang::Ru,key)).collect();
        assert!(missing.is_empty(), "Russian missing previously translated keys: {missing:?}");
    }
    #[test]
    fn plurals_and_dates() {
        let p = ["plik", "pliki", "plików"];
        let r = ["файл", "файла", "файлов"];
        let f = |n| plural(n, "file", "files", p, r);
        let day = crate::date::Date::new(2026, 12, 24);
        assert_eq!((f(1), f(2)), ("1 file".into(), "2 files".into()));
        set_language(Lang::Pl);
        assert_eq!(language_code(), "pl");
        assert!(decimal_comma());
        assert!(known(Lang::Pl, "Home"));
        assert_ne!(tr("Home"), "Home");
        assert_eq!((0..7).map(|d| capital(weekday(d))).collect::<String>(), "PoniedziałekWtorekŚrodaCzwartekPiątekSobotaNiedziela");
        assert_eq!([f(1), f(3), f(5), f(12), f(22)], ["1 plik", "3 pliki", "5 plików", "12 plików", "22 pliki"].map(String::from));
        assert_eq!(long_date(day), "czwartek, 24 grudnia");
        set_language(Lang::Ru);
        assert_eq!(language_code(), "ru");
        assert!(decimal_comma());
        assert!(known(Lang::Ru, "Home"));
        assert_eq!([0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111].map(f),
            ["0 файлов", "1 файл", "2 файла", "4 файла", "5 файлов", "11 файлов", "12 файлов", "14 файлов", "21 файл", "22 файла", "25 файлов", "101 файл", "111 файлов"].map(String::from));
        assert_eq!(long_date(day), "четверг, 24 декабря");
        assert_eq!(capital(weekday(0)), "Понедельник");
        assert_eq!((0..7).map(weekday_short).collect::<Vec<_>>(), ["пн", "вт", "ср", "чт", "пт", "сб", "вс"]);
        assert_eq!((1..=12).map(month).collect::<Vec<_>>(), ["Январь","Февраль","Март","Апрель","Май","Июнь","Июль","Август","Сентябрь","Октябрь","Ноябрь","Декабрь"]);
        for (m, gen) in ["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"].iter().enumerate() {
            assert!(long_date(crate::date::Date::new(2026,m as u8+1,1)).ends_with(gen));
        }
        // Missing translations always return the English key, never a panic or another language.
        let missing = "__not_a_real_translation__";
        assert_eq!(tr(missing), missing);
        assert_ne!(tr("Home"), "Home");
        set_language(Lang::En);
        assert_eq!(language_code(), "en");
        assert!(!decimal_comma());
        assert_eq!(tr("Home"),"Home");
        assert_eq!(long_date(day), "Thursday, December 24");
        set_language(Lang::Auto);
        assert_eq!(language(),Lang::En);
    }


    #[test]
    fn all_locale_codes_display_and_detect() {
        assert_eq!(locales().len(),38);
        let old=["en","cs","de","es","fr","it","hu","pl","pt","vi","tr","ru","ja","zh-cn","zh-tw","ko"];
        assert_eq!(locales()[..old.len()].iter().map(|l|l.code).collect::<Vec<_>>(),old);
        assert!(find("ar").is_none()&&find("fa").is_none());
        let mut seen = std::collections::HashSet::new();
        for locale in locales() {
            assert_ne!(locale.lang, Lang::Auto);
            assert!(seen.insert(locale.code));
            assert_eq!(Lang::from_code(locale.code), Some(locale.lang));
            assert_eq!(find(locale.code).map(|l| l.lang), Some(locale.lang));
            set_language(locale.lang);
            assert_eq!(language_code(), locale.code);
            assert_eq!(language(), locale.lang);
            assert!(!locale.name().is_empty());
            assert_eq!(detect(tag()), locale.lang);
            if locale.lang != Lang::En {
                assert_ne!(tr("Settings"), "Settings", "base translation {}", locale.code);
            }
            assert_eq!(tr("__unknown_fork_key__"), "__unknown_fork_key__");
        }
        for (name, lang) in [("zh-CN", Lang::ZhCn), ("zh-Hans-SG", Lang::ZhCn),
            ("zh-TW", Lang::ZhTw), ("zh-HK", Lang::ZhTw), ("zh-Hant-MO", Lang::ZhTw),
            ("pt-BR", Lang::Pt), ("de-AT", Lang::De), ("PL_pl", Lang::Pl),
            ("ru-RU", Lang::Ru), ("sv-SE", Lang::Sv), ("uk-UA",Lang::Uk), ("bn-BD",Lang::Bn), ("nb-NO",Lang::Nb),
            ("nn-NO",Lang::Nb), ("sr-Latn-RS",Lang::Sr), ("ar-SA",Lang::En), ("fa-IR",Lang::En), ("deceptive", Lang::En), ("", Lang::En)] {
            assert_eq!(detect(name), lang, "display language {name}");
        }
        set_language(Lang::Auto);
        assert_eq!(language(), Lang::En);
    }

    #[test]
    fn all_legacy_polish_and_russian_values_win() {
        // All 757 original PL and 1017 original RU values (including the
        // 158 differing RU translations) still win. The released main adds
        // exactly eight Polish and seven Russian display-profile labels;
        // The tray, Spotify volume and mixer reviews append only their exact labels.
        const PL_DISPLAY:&str=concat!(
            "Panels by display = Panele według ekranu\n",
            "Main display = Ekran główny\n",
            "Shared = Wspólne\n",
            "Apps and time = Aplikacje i czas\n",
            "Custom = Własne\n",
            "Time only = Tylko godzina\n",
            "Only open apps on this display = Tylko okna tego ekranu\n",
            "Hide Start button = Ukryj przycisk Start\n");
        const RU_DISPLAY:&str=concat!(
            "Panels by display = Панели по мониторам\n",
            "Main display = Основной монитор\n",
            "Shared = Общие\n",
            "Apps and time = Приложения и время\n",
            "Time only = Только время\n",
            "Only open apps on this display = Только окна этого монитора\n",
            "Hide Start button = Скрыть кнопку «Пуск»\n");
        const PL_TRAY:&str=concat!(
            "Windows blocked this tray action. Open the app directly. = Windows zablokował tę akcję w zasobniku. Otwórz aplikację bezpośrednio.\n",
            "The tray app did not accept the complete click. = Aplikacja w zasobniku nie przyjęła całego kliknięcia.\n",
            "Could not verify this tray icon. Open the app directly. = Nie można zweryfikować tej ikony w zasobniku. Otwórz aplikację bezpośrednio.\n");
        const RU_TRAY:&str=concat!(
            "Windows blocked this tray action. Open the app directly. = Windows заблокировала действие со значком в трее. Откройте приложение напрямую.\n",
            "The tray app did not accept the complete click. = Приложение в трее не приняло нажатие полностью.\n",
            "Could not verify this tray icon. Open the app directly. = Не удалось проверить значок в трее. Откройте приложение напрямую.\n");
        const PL_VOLUME:&str="Local Windows app volume = Głośność Spotify w Windows\n";
        const RU_VOLUME:&str="Local Windows app volume = Громкость Spotify в Windows\n";
        const PL_MIXER:&str=concat!(
            "Show per-app audio routing = Pokaż wyjścia dźwięku aplikacji\n",
            "Existing Windows output assignments are kept. = Dotychczasowe przypisania wyjść w Windows pozostają bez zmian.\n");
        const RU_MIXER:&str=concat!(
            "Show per-app audio routing = Показывать вывод звука по приложениям\n",
            "Existing Windows output assignments are kept. = Текущие назначения устройств в Windows сохраняются.\n");
        for (lang, original_size, data, display, tray, volume, mixer) in [(Lang::Pl,757,include_str!("pl.txt"),PL_DISPLAY,PL_TRAY,PL_VOLUME,PL_MIXER),(Lang::Ru,1017,include_str!("ru.txt"),RU_DISPLAY,RU_TRAY,RU_VOLUME,RU_MIXER)] {
            let original=data.strip_suffix(mixer).expect("exact mixer labels").strip_suffix(volume).expect("exact Spotify volume label").strip_suffix(tray).expect("exact tray diagnostics").strip_suffix(display).expect("exact main-only appended labels");
            let old:HashMap<_,_>=original.lines().filter_map(|l|l.split_once(" = ")).filter(|(k,v)|!k.is_empty()&&!v.is_empty()).collect();
            assert_eq!(old.len(),original_size);
            let legacy = legacy_table(lang).unwrap();
            assert_eq!(legacy.len(), original_size+display.lines().count()+tray.lines().count()+volume.lines().count()+mixer.lines().count());
            set_language(lang);
            for (key,value) in old {
                assert_eq!(tr(key),value,"{lang:?}: original {key}");
                assert!(known(lang,key));
            }
            for (key,value) in display.lines().chain(tray.lines()).chain(volume.lines()).chain(mixer.lines()).map(|l|l.split_once(" = ").unwrap()) {
                assert_eq!(tr(key),value,"{lang:?}: appended display/tray/volume/mixer label {key}");
                assert!(known(lang,key));
            }
            let locale = current();
            for (&key, &value) in &locale.texts().one {
                if !legacy.contains_key(key) { assert_eq!(tr(key), value, "new upstream key {key}"); }
            }
        }
        let fork_only = "1. Redirect URI";
        assert!(legacy_table(Lang::Ru).unwrap().contains_key(fork_only));
        assert!(!find("ru").unwrap().texts().one.contains_key(fork_only));
        for locale in locales().iter().filter(|l| !matches!(l.lang, Lang::Ru | Lang::Pl)) {
            set_language(locale.lang);
            assert_eq!(tr(fork_only), fork_only, "English fallback {}", locale.code);
        }
    }

    #[test]
    fn typed_languages_are_separate_from_display_and_isolated_between_tests() {
        set_language(Lang::Ja);
        set_typed(&["de-DE".into(), "zh-HK".into(), "unknown".into()]);
        let contains = |active: &[&Words], code| active.iter().any(|w| std::ptr::eq(*w, find(code).unwrap().words()));
        let active = words();
        for code in ["en", "pl", "ru", "ja", "de", "zh-tw"] { assert!(contains(&active, code)); }
        for code in ["zh-cn", "ko", "vi"] { assert!(!contains(&active, code)); }
        assert_eq!(language(), Lang::Ja);
        std::thread::spawn(|| {
            assert_eq!(language(), Lang::En);
            assert_eq!(words().len(), 3);
            set_language(Lang::Tr);
            assert_eq!(language(), Lang::Tr);
        }).join().unwrap();
        assert_eq!(language(), Lang::Ja);
        assert!(contains(&words(), "de"));
        set_typed(&[]);
        assert!(!contains(&words(), "de"));
    }

    #[test]
    fn new_locale_number_and_date_forms() {
        let d = crate::date::Date::new(2026, 12, 24);
        for (lang, days, month_year_text, windows) in [
            (Lang::Cs, "čtvrtek 24. prosince", "Prosinec 2026", "5 oken"),
            (Lang::De, "Donnerstag, 24. Dezember", "Dezember 2026", "5 Fenster"),
            (Lang::Es, "jueves, 24 de diciembre", "Diciembre de 2026", "5 ventanas"),
            (Lang::Hu, "december 24., csütörtök", "2026. december", "5 ablak"),
            (Lang::Vi, "Thứ Năm, 24 tháng 12", "Tháng 12, 2026", "5 cửa sổ"),
            (Lang::Ja, "12月24日 木曜日", "2026年12月", "5 個のウィンドウ"),
            (Lang::Ko, "12월 24일 목요일", "2026년 12월", "창 5개"),
            (Lang::ZhCn, "12月24日 星期四", "2026年12月", "5 个窗口"),
        ] {
            set_language(lang);
            assert_eq!(long_date(d), days);
            assert_eq!(month_year(d), month_year_text);
            assert_eq!(plural(5, "window", "windows", ["forbidden"; 3], ["forbidden"; 3]), windows);
            assert_eq!(plural(2, "unknown", "unknowns", ["forbidden"; 3], ["forbidden"; 3]), "2 unknowns");
        }
        set_language(Lang::Tr);
        assert_eq!(percent(50), "%50");
        assert_eq!(exact(90), "1dk 30sn");
        set_language(Lang::Fr);
        assert_eq!([0,1,2].map(|n| plural(n,"day","days",["";3],["";3])), ["0 jour","1 jour","2 jours"].map(String::from));
        set_language(Lang::Ru);
        assert_eq!(exact(90), "1 мин 30 с");
        set_language(Lang::Pl);
        assert_eq!(exact(90), "1m 30s");
    }

    #[test]
    fn expanded_ltr_locale_numeric_and_date_outputs_match_upstream_catalogues(){
        let d=crate::date::Date::new(2026,12,24);
        for (lang,day,month,windows) in [
            (Lang::Bg, "четвъртък, 24 декември", "Декември 2026 г.", "5 прозореца"),
            (Lang::Bn, "বৃহস্পতিবার, 24 ডিসেম্বর", "ডিসেম্বর 2026", "5 উইন্ডো"),
            (Lang::Ca, "dijous, 24 de desembre", "Desembre de 2026", "5 finestres"),
            (Lang::Da, "torsdag den 24. december", "December 2026", "5 vinduer"),
            (Lang::El, "Πέμπτη 24 Δεκεμβρίου", "Δεκέμβριος 2026", "5 παράθυρα"),
            (Lang::Et, "neljapäev, 24. detsember", "Detsember 2026", "5 akent"),
            (Lang::Fi, "torstai 24. joulukuuta", "Joulukuu 2026", "5 ikkunaa"),
            (Lang::Hi, "गुरुवार, 24 दिसंबर", "दिसंबर 2026", "5 विंडो"),
            (Lang::Hr, "četvrtak, 24. prosinca", "Prosinac 2026.", "5 prozora"),
            (Lang::Id, "Kamis, 24 Desember", "Desember 2026", "5 jendela"),
            (Lang::Kk, "бейсенбі, 24 желтоқсан", "Желтоқсан 2026", "5 терезе"),
            (Lang::Lt, "ketvirtadienis, gruodžio 24 d.", "2026 m. gruodis", "5 langai"),
            (Lang::Lv, "ceturtdiena, 24. decembris", "2026. gada decembris", "5 logi"),
            (Lang::Nb, "torsdag 24. desember", "Desember 2026", "5 vinduer"),
            (Lang::Nl, "donderdag 24 december", "December 2026", "5 vensters"),
            (Lang::Ro, "joi, 24 decembrie", "Decembrie 2026", "5 ferestre"),
            (Lang::Sk, "štvrtok, 24. decembra", "December 2026", "5 okien"),
            (Lang::Sl, "četrtek, 24. december", "December 2026", "5 oken"),
            (Lang::Sr, "četvrtak, 24. decembar", "Decembar 2026.", "5 prozora"),
            (Lang::Sv, "torsdag 24 december", "December 2026", "5 fönster"),
            (Lang::Th, "วันพฤหัสบดีที่ 24 ธันวาคม", "ธันวาคม 2026", "5 หน้าต่าง"),
            (Lang::Uk, "четвер, 24 грудня", "Грудень 2026", "5 вікон"),
        ]{
            set_language(lang);
            assert_eq!(long_date(d),day,"{lang:?}");assert_eq!(month_year(d),month,"{lang:?}");
            assert_eq!(plural(5,"window","windows",["invalid";3],["invalid";3]),windows,"{lang:?}");
        }
        let windows=|n|plural(n,"window","windows",["invalid";3],["invalid";3]);
        set_language(Lang::Ro);
        assert_eq!([0,1,2,20,101].map(windows),["0 ferestre","1 fereastră","2 ferestre","20 de ferestre","101 ferestre"].map(String::from));
        set_language(Lang::Sl);
        assert_eq!([1,2,3,5,101,102,104].map(windows),["1 okno","2 okni","3 okna","5 oken","101 okno","102 okni","104 okna"].map(String::from));
        set_language(Lang::Lt);
        assert_eq!([0,1,2,11,21,22].map(windows),["0 langų","1 langas","2 langai","11 langų","21 langas","22 langai"].map(String::from));
        assert_eq!(percent(50),"50\u{a0}%");
        set_language(Lang::Lv);
        assert_eq!([0,1,11,21,22].map(windows),["0 logi","1 logs","11 logi","21 logs","22 logi"].map(String::from));
        set_language(Lang::Uk);
        assert_eq!([1,2,11,21,22].map(windows),["1 вікно","2 вікна","11 вікон","21 вікно","22 вікна"].map(String::from));
        // The previous sixteen never had the upstream 0.7.1 half-day key:
        // preserve their exact hour/second strings while using the new data.
        for l in &locales()[..16]{set_language(l.lang);assert_eq!(crate::date::clock(13*60+5,false),"1:05 PM");
            assert_eq!(crate::date::wall_clock(13*3600+5*60+7,false,true),"1:05:07 PM");}
        for (lang,pm) in [(Lang::Bg,"сл.об."),(Lang::El,"μ.μ."),(Lang::Ca,"p. m."),(Lang::Bn,"PM")]{
            set_language(lang);assert_eq!(crate::date::clock(13*60+5,false),format!("1:05 {pm}"));
            assert_eq!(crate::date::wall_clock(13*3600+5*60+7,false,true),format!("1:05:07 {pm}"));
            assert_eq!(crate::date::wall_clock(13*3600+5*60+7,true,true),"13:05:07");
        }
        set_language(Lang::En);
    }

    #[test]
    fn new_ltr_words_are_opt_in_by_selected_or_typed_language(){
        let today=crate::date::Date::new(2026,12,24);set_typed(&[]);
        for l in &locales()[16..]{
            set_language(l.lang);
            let tomorrow=l.words().tomorrow.first().expect("catalogue tomorrow");
            let text=format!("Fixture {tomorrow} 15:30");
            let parsed=crate::quickadd::parse(&text,today).unwrap_or_else(||panic!("{}: {text}",l.code));
            assert_eq!(parsed.day,today.add(1),"{}: {text}",l.code);
            assert_eq!(parsed.minutes,Some(15*60+30),"{}: {text}",l.code);
            assert_eq!(parsed.title,"Fixture","{}: {text}",l.code);
        }
        set_language(Lang::Ru);set_typed(&["uk-UA".into(),"bn-BD".into(),"sr-Latn-RS".into()]);
        let active=words();let exact=|code|active.iter().any(|w|std::ptr::eq(*w,find(code).unwrap().words()));
        for code in ["en","pl","ru","uk","bn","sr"]{assert!(exact(code),"{code}");}
        assert!(!exact("th"));assert_eq!(language(),Lang::Ru);
        set_typed(&[]);assert!(!words().iter().any(|w|std::ptr::eq(*w,find("uk").unwrap().words())));
        set_language(Lang::En);
    }

    #[test]
    fn catalogs_are_whole() {
        assert_eq!(LOCALES[SOURCE].code, "en");
        assert!(LOCALES[SOURCE].texts().one.is_empty());
        let codes: HashSet<_> = LOCALES.iter().map(|l| l.code).collect();
        assert_eq!(codes.len(), LOCALES.len(), "a code is used twice");
        let mut tags = HashSet::new();
        for l in &LOCALES {
            let c = l.head();
            assert!(!c.name.is_empty(), "{}: no name", l.code);
            assert!(c.tags.iter().all(|t| tags.insert(t)), "{}: a tag is used twice", l.code);
            for (what, n, v) in [("months", 12, &c.months), ("months_nominative", 12, &c.months_nominative), ("days", 7, &c.days), ("days_short", 7, &c.days_short), ("units", 4, &c.units)] {
                assert_eq!(v.len(), n, "{}: {what}", l.code);
                assert!(v.iter().all(|x| !x.is_empty()), "{}: {what} has an empty one", l.code);
            }
            assert_eq!(c.percent.matches("{}").count(), 1, "{}: percent", l.code);
            assert!(c.half_days.iter().all(|f|f.matches("{}").count()==1),"{}: half day",l.code);
            assert!(["{weekday}", "{day}", "{month}"].iter().all(|p| c.long_date.contains(p)), "{}: long_date", l.code);
            assert!(["{month}", "{year}"].iter().all(|p| c.month_year.contains(p)), "{}: month_year", l.code);
            let w = &c.words;
            assert!(w.days.len() == 7 && w.days.iter().chain([&w.today, &w.tomorrow, &w.hours, &w.minutes, &w.seconds, &w.timer]).all(|p| !p.is_empty()), "{}: @add_", l.code);
            assert!(w.short.iter().all(|s| w.days.iter().any(|d| d.contains(s))) && w.at.iter().all(|a| w.joiners.contains(a)), "{}: @add_short or @add_at", l.code);
        }
        let established=find("pl").unwrap().texts();let added=find("bg").unwrap().texts();
        assert_eq!((established.one.len(),established.forms.len()),(525,8));
        assert_eq!((added.one.len(),added.forms.len()),(918,8));
        for (index,l) in LOCALES.iter().enumerate().skip(1) {
            let first=if index<16{established}else{added};
            let c = l.texts();
            let mut lines = HashSet::new();
            for line in l.source.lines().filter(|l| !l.starts_with('@')) {
                let (key, value) = line.split_once(" = ").expect("invalid translation entry");
                assert!(lines.insert(key), "{}: duplicate key: {key}", l.code);
                assert!(!value.trim().is_empty(), "{}: empty translation: {key}", l.code);
                if key.contains('|') {
                    assert_eq!(c.forms[key].len(), l.head().rule.forms(), "{}: forms of {key}", l.code);
                    assert!(c.forms[key].iter().all(|f| !f.is_empty()), "{}: empty form of {key}", l.code);
                } else {
                    assert_eq!(key.matches("{}").count(), value.matches("{}").count(), "{}: placeholders: {key}", l.code);
                }
            }
            let (a, b): (HashSet<_>, HashSet<_>) = (c.one.keys().collect(), first.one.keys().collect());
            assert_eq!(a, b, "{}: not the same texts as its retained edition", l.code);
            let (a, b): (HashSet<_>, HashSet<_>) = (c.forms.keys().collect(), first.forms.keys().collect());
            assert_eq!(a, b, "{}: not the same forms as its retained edition", l.code);
        }
    }
}
