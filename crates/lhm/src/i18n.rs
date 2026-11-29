//! Interface translations. English strings are the keys.

pub fn tr(russian: bool, key: &'static str) -> &'static str {
    if !russian {
        return key;
    }
    RU.iter().find(|(en, _)| *en == key).map_or(key, |(_, ru)| ru)
}

const RU: &[(&str, &str)] = &[
    ("File", "Файл"),
    ("Save Report…", "Сохранить отчёт…"),
    ("Reset Sensor Settings…", "Сбросить настройки датчиков…"),
    ("Names, visibility, colors, gadget and tray choices of all sensors will be reset.", "Имена, видимость, цвета, выбор для гаджета и трея будут сброшены для всех датчиков."),
    ("Reset", "Сбросить"),
    ("Hardware", "Оборудование"),
    ("Motherboard", "Материнская плата"),
    ("CPU", "Процессор"),
    ("RAM", "Оперативная память"),
    ("Swap", "Подкачка"),
    ("GPU", "Видеокарта"),
    ("Storage Devices", "Накопители"),
    ("Exclude USB Devices", "Исключить USB-накопители"),
    ("Network", "Сеть"),
    ("Batteries", "Батареи"),
    ("Exit", "Выход"),
    ("View", "Вид"),
    ("Reset Min/Max", "Сбросить мин./макс."),
    ("Expand All Nodes", "Развернуть всё"),
    ("Collapse All Nodes", "Свернуть всё"),
    ("Reset Plot", "Очистить график"),
    ("Show Hidden Sensors", "Показывать скрытые датчики"),
    ("Show Plot", "Показывать график"),
    ("Show Gadget", "Показывать гаджет"),
    ("Columns", "Столбцы"),
    ("Sensor", "Датчик"),
    ("Value", "Значение"),
    ("Min", "Мин."),
    ("Max", "Макс."),
    ("Voltages", "Напряжения"),
    ("Powers", "Мощность"),
    ("Clocks", "Частоты"),
    ("Temperatures", "Температуры"),
    ("Load", "Загрузка"),
    ("Fans", "Вентиляторы"),
    ("Levels", "Уровни"),
    ("Data", "Данные"),
    ("Throughput", "Скорость передачи"),
    ("Options", "Настройки"),
    ("Start Minimized", "Запускать свёрнутым в трей"),
    ("Minimize to Tray On Close", "Сворачивать в трей при закрытии"),
    ("Run On Startup", "Запускать при входе в систему"),
    ("Gadget…", "Гаджет…"),
    ("Gadget", "Гаджет"),
    ("Language", "Язык"),
    ("Automatic", "Автоматически"),
    ("Temperature Unit", "Единицы температуры"),
    ("Celsius", "Цельсий"),
    ("Fahrenheit", "Фаренгейт"),
    ("Theme", "Тема"),
    ("System", "Системная"),
    ("Dark", "Тёмная"),
    ("Light", "Светлая"),
    ("Plot Location", "Расположение графика"),
    ("Bottom", "Снизу"),
    ("Right", "Справа"),
    ("Stroke Thickness", "Толщина линий"),
    ("Log Sensors", "Вести журнал датчиков"),
    ("Log Settings…", "Настройки журнала…"),
    ("Log Settings", "Настройки журнала"),
    ("Folder (empty = default)", "Папка (пусто = по умолчанию)"),
    ("Logging Interval", "Интервал записи журнала"),
    ("File Rotation", "Ротация файлов"),
    ("Per Session", "На каждый запуск"),
    ("Daily", "Ежедневно"),
    ("Update Interval", "Интервал обновления"),
    ("Sensor Values Time Window", "Временное окно графика"),
    ("Remote Web Server", "Веб-сервер"),
    ("Run", "Запустить"),
    ("Web Server Settings…", "Настройки веб-сервера…"),
    ("Web Server Settings", "Настройки веб-сервера"),
    ("Address", "Адрес"),
    ("This computer only", "Только этот компьютер"),
    ("All interfaces", "Все интерфейсы"),
    ("Port", "Порт"),
    ("User", "Пользователь"),
    ("Password", "Пароль"),
    ("Authentication is active when both user and password are set. It is sent unencrypted.", "Авторизация включена, если заданы и пользователь, и пароль. Передаётся без шифрования."),
    ("Anyone on the network can see the sensors.", "Датчики увидит любой в сети."),
    ("Open Config File", "Открыть файл настроек"),
    ("Help", "Справка"),
    ("About", "О программе"),
    ("Hardware sensors monitor for Linux", "Монитор датчиков оборудования для Linux"),
    ("Version", "Версия"),
    ("Config", "Настройки"),
    ("Rename", "Переименовать"),
    ("Empty restores the original name.", "Пустое поле вернёт исходное имя."),
    ("Hide", "Скрыть"),
    ("Unhide", "Не скрывать"),
    ("Pen Color…", "Цвет линии…"),
    ("Pen Color", "Цвет линии"),
    ("Reset Pen Color", "Сбросить цвет линии"),
    ("Show in Plot", "Показывать на графике"),
    ("Show in Tray", "Показывать в трее"),
    ("Show in Gadget", "Показывать в гаджете"),
    ("Show All in Gadget", "Показывать все в гаджете"),
    ("Remove All from Gadget", "Убрать все из гаджета"),
    ("Gadget Defaults", "Набор гаджета по умолчанию"),
    ("OK", "OK"),
    ("Cancel", "Отмена"),
    ("Close", "Закрыть"),
    ("Error", "Ошибка"),
    ("Saved", "Сохранено"),
    ("Waiting for sensors…", "Ожидание датчиков…"),
    ("Select sensors for the plot with the checkboxes in the list.", "Отметьте датчики для графика флажками в списке."),
    ("Hide/Show Main Window", "Скрыть/показать главное окно"),
    ("Hardware Names", "Названия оборудования"),
    ("Lock Position and Size", "Закрепить положение и размер"),
    ("Always on Top", "Поверх всех окон"),
    ("Font Size", "Размер шрифта"),
    ("Opacity", "Непрозрачность"),
    ("Hide Gadget", "Скрыть гаджет"),
    ("Remove Icon", "Убрать значок"),
    ("Font", "Шрифт"),
    ("Font Color", "Цвет шрифта"),
    ("Header Color", "Цвет заголовков"),
    ("Background Color", "Цвет фона"),
    ("Bar Color", "Цвет полос"),
    ("Bar Background", "Фон полос"),
    ("Corner Radius", "Скругление углов"),
    ("Width", "Ширина"),
    ("Layer", "Слой"),
    ("Desktop, below icons", "Рабочий стол, под значками"),
    ("Desktop, below windows", "Рабочий стол, под окнами"),
    ("Above windows", "Над окнами"),
    ("Above everything", "Поверх всего"),
    ("Corner", "Угол экрана"),
    ("Top left", "Сверху слева"),
    ("Top right", "Сверху справа"),
    ("Bottom left", "Снизу слева"),
    ("Bottom right", "Снизу справа"),
    ("Monitor", "Монитор"),
    ("Click-Through", "Пропускать клики насквозь"),
    ("CPU Core Clocks", "Частоты ядер процессора"),
    ("Default Style", "Оформление по умолчанию"),
    ("s", "с"),
    ("min", "мин"),
    ("h", "ч"),
    ("ms", "мс"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique() {
        for (i, (key, _)) in RU.iter().enumerate() {
            assert!(!RU[..i].iter().any(|(k, _)| k == key), "duplicate {key:?}");
        }
        assert_eq!(tr(true, "File"), "Файл");
        assert_eq!(tr(false, "File"), "File");
    }

    /// Every literal passed to a translation call must be in the table.
    #[test]
    fn everything_is_translated() {
        let sources = [
            include_str!("window/mod.rs"),
            include_str!("window/dialogs.rs"),
            include_str!("window/plot.rs"),
            include_str!("gadget_menu.rs"),
            include_str!("tray.rs"),
        ];
        for source in sources {
            let calls = [" t(\"", "(t(\"", ".t(\"", "(ui, \""];
            for part in calls.iter().flat_map(|call| source.split(call).skip(1)) {
                let key = part.split('"').next().unwrap_or_default();
                assert!(RU.iter().any(|(k, _)| *k == key), "missing translation: {key:?}");
            }
        }
    }
}
