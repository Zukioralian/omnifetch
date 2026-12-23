//! Russian translations of the default module key labels
//! (`[style] key_language = ru`, or `auto` on a Russian locale).
//!
//! Only the label text is translated: module IDs, JSON output and
//! `[keys]` overrides are untouched, and a `[keys]` entry always wins
//! over the translation. Layout modules without a label (`title`,
//! `separator`, `break`) have no translation. Proper nouns and
//! abbreviations that are identical in Russian (BIOS, TPM, Vulkan,
//! DNS, Wi-Fi, …) deliberately keep their spelling.

use super::ModuleInfo;

/// The label to show for a module: the Russian translation when
/// `russian` is set and one exists, otherwise the English default.
pub fn default_key(info: &ModuleInfo, russian: bool) -> &'static str {
    if russian && let Some(translated) = key_ru(info.id) {
        return translated;
    }
    info.default_key
}

/// Russian label for a module ID, or `None` for layout modules that
/// have no label at all.
pub fn key_ru(id: &str) -> Option<&'static str> {
    Some(match id {
        // System
        "os" => "ОС",
        "kernel" => "Ядро",
        "bootmgr" => "Загрузчик",
        "initsystem" => "Система инициализации",
        "security" => "Безопасность",
        "host" => "Хост",
        "board" => "Мат. плата",
        "bios" => "BIOS",
        "tpm" => "TPM",
        "chassis" => "Корпус",
        "uptime" => "Время работы",
        "loadavg" => "Средняя нагрузка",
        "processes" => "Процессы",
        "packages" => "Пакеты",
        "datetime" => "Дата и время",
        "locale" => "Локаль",
        "users" => "Пользователи",
        "version" => "Omnifetch",
        // Visual / Shell
        "shell" => "Оболочка",
        "terminal" => "Терминал",
        "terminalfont" => "Шрифт терминала",
        "terminalsize" => "Размер терминала",
        "terminaltheme" => "Тема терминала",
        "editor" => "Редактор",
        "wm" => "Оконный менеджер",
        "wmtheme" => "Тема WM",
        "de" => "Рабочий стол",
        "theme" => "Тема",
        "icons" => "Иконки",
        "font" => "Шрифт",
        "cursor" => "Курсор",
        "wallpaper" => "Обои",
        // Hardware
        "cpu" => "Процессор",
        "cpucache" => "Кэш процессора",
        "cputemp" => "Темп. процессора",
        "cpuusage" => "Загрузка процессора",
        "powerprofile" => "Профиль питания",
        "poweradapter" => "Адаптер питания",
        "gpu" => "Видеокарта",
        "gpudriver" => "Драйвер видеокарты",
        "vulkan" => "Vulkan",
        "opengl" => "OpenGL",
        "opencl" => "OpenCL",
        "memory" => "Память",
        "swap" => "Подкачка",
        "disk" => "Диск",
        "physicaldisk" => "Накопитель",
        "physicalmemory" => "Тип ОЗУ",
        "diskio" => "Ввод/вывод диска",
        "brightness" => "Яркость",
        "battery" => "Батарея",
        "display" => "Дисплей",
        "displayserver" => "Дисплейный сервер",
        "resolution" => "Разрешение",
        // Peripherals
        "keyboard" => "Клавиатура",
        "mouse" => "Мышь",
        "touchpad" => "Тачпад",
        "camera" => "Камера",
        "gamepad" => "Геймпад",
        "bluetooth" => "Bluetooth",
        "bluetoothradio" => "BT-контроллер",
        "monitor" => "Монитор",
        "audioserver" => "Аудио",
        "sound" => "Звуковая карта",
        // Network
        "netadapter" => "Сетевой адаптер",
        "localip" => "Локальный IP",
        "dns" => "DNS",
        "wifi" => "Wi-Fi",
        "netio" => "Сетевой трафик",
        "publicip" => "Внешний IP",
        "weather" => "Погода",
        // System Detail
        "btrfs" => "Btrfs",
        "zpool" => "Zpool",
        "codec" => "Кодеки",
        "lm" => "Датчики",
        "containers" => "Контейнеры",
        "command" => "Команда",
        "custom" => "Текст",
        "top" => "Топ по памяти",
        // Content
        "quote" => "Цитата",
        "git" => "Git",
        "devenv" => "Среда разработки",
        // Layout
        "colors" => "Цвета",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ALL_MODULES;

    /// Labels that are legitimately spelled the same in Russian:
    /// proper nouns, protocol names and universal abbreviations.
    const SAME_IN_RUSSIAN: &[&str] = &[
        "bios",
        "tpm",
        "version",
        "vulkan",
        "opengl",
        "opencl",
        "bluetooth",
        "dns",
        "wifi",
        "btrfs",
        "zpool",
        "git",
    ];

    #[test]
    fn every_labelled_module_has_a_russian_label() {
        for module in ALL_MODULES {
            if module.default_key.is_empty() {
                assert_eq!(
                    key_ru(module.id),
                    None,
                    "layout module {} has no label to translate",
                    module.id
                );
                assert_eq!(default_key(module, true), "");
            } else {
                let translated = key_ru(module.id)
                    .unwrap_or_else(|| panic!("no Russian label for {}", module.id));
                assert!(
                    !translated.is_empty(),
                    "empty Russian label for {}",
                    module.id
                );
                if !SAME_IN_RUSSIAN.contains(&module.id) {
                    assert_ne!(
                        translated, module.default_key,
                        "label for {} was not translated",
                        module.id
                    );
                }
                assert_eq!(default_key(module, true), translated);
                assert_eq!(default_key(module, false), module.default_key);
            }
        }
        assert!(key_ru("no-such-module").is_none());
    }
}
