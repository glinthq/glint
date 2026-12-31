//! Command titles, by command id. The English stays in `glint-settings/src/commands.rs`; a palette
//! command added there needs its title here in the same change (`glint-settings/tests/russian.rs`
//! checks it). The category is not part of the title: the palette writes «Категория: Название».

/// `(command id, Russian title)`, in the order of `BUILTIN_COMMANDS`.
pub(crate) const COMMANDS: &[(&str, &str)] = &[
    // File
    ("workbench.action.quickOpen", "Перейти к файлу..."),
    (
        "workbench.action.files.newUntitledFile",
        "Новый текстовый файл без имени",
    ),
    ("workbench.action.files.openFileFolder", "Открыть..."),
    ("workbench.action.openRecent", "Открыть недавние..."),
    ("workbench.action.files.save", "Сохранить"),
    ("workbench.action.files.saveAs", "Сохранить как..."),
    ("workbench.action.files.saveAll", "Сохранить все"),
    (
        "workbench.action.files.revert",
        "Отменить изменения в файле",
    ),
    ("workbench.action.closeActiveEditor", "Закрыть редактор"),
    ("workbench.action.closeAllEditors", "Закрыть все редакторы"),
    (
        "workbench.action.reopenClosedEditor",
        "Повторно открыть закрытый редактор",
    ),
    ("workbench.action.newWindow", "Новое окно"),
    ("workbench.action.quit", "Завершить"),
    ("workbench.action.closeWindow", "Закрыть окно"),
    // Edit
    ("undo", "Отменить"),
    ("redo", "Повторить"),
    ("editor.action.clipboardCutAction", "Вырезать"),
    ("editor.action.clipboardCopyAction", "Копировать"),
    ("editor.action.clipboardPasteAction", "Вставить"),
    ("actions.find", "Найти"),
    ("editor.action.startFindReplaceAction", "Заменить"),
    ("editor.action.nextMatchFindAction", "Найти далее"),
    ("editor.action.previousMatchFindAction", "Найти ранее"),
    (
        "editor.action.commentLine",
        "Переключить комментарий строки",
    ),
    (
        "editor.action.blockComment",
        "Переключить комментарий блока",
    ),
    ("editor.action.indentLines", "Увеличить отступ строки"),
    ("editor.action.outdentLines", "Уменьшить отступ строки"),
    ("editor.emmet.action.matchTag", "Перейти к парному тегу"),
    (
        "editor.action.linkedEditing",
        "Начать связанное редактирование",
    ),
    (
        "editor.action.moveLinesUpAction",
        "Переместить строку вверх",
    ),
    (
        "editor.action.moveLinesDownAction",
        "Переместить строку вниз",
    ),
    ("editor.action.copyLinesUpAction", "Копировать строку вверх"),
    (
        "editor.action.copyLinesDownAction",
        "Копировать строку вниз",
    ),
    ("editor.action.deleteLines", "Удалить строку"),
    ("editor.action.insertLineAfter", "Вставить строку ниже"),
    ("editor.action.insertLineBefore", "Вставить строку выше"),
    ("editor.action.joinLines", "Объединить строки"),
    ("editor.action.formatDocument", "Форматировать документ"),
    (
        "editor.action.formatSelection",
        "Форматировать выделенный фрагмент",
    ),
    (
        "editor.action.formatDocument.multiple",
        "Форматировать документ с помощью…",
    ),
    ("editor.action.rename", "Переименовать символ"),
    ("editor.action.triggerSuggest", "Вызвать подсказки"),
    ("editor.action.quickFix", "Быстрое исправление..."),
    (
        "editor.action.showHover",
        "Показать подсказку при наведении",
    ),
    ("editor.fold", "Свернуть"),
    ("editor.unfold", "Развернуть"),
    ("editor.action.transposeLetters", "Поменять местами буквы"),
    (
        "editor.action.addCommentLine",
        "Добавить комментарий строки",
    ),
    (
        "editor.action.removeCommentLine",
        "Удалить комментарий строки",
    ),
    (
        "editor.action.trimTrailingWhitespace",
        "Удалить пробелы в конце строк",
    ),
    (
        "editor.action.indentUsingSpaces",
        "Отступ с помощью пробелов",
    ),
    (
        "editor.action.indentUsingTabs",
        "Отступ с помощью табуляций",
    ),
    (
        "editor.action.changeTabDisplaySize",
        "Изменить отображаемый размер табуляции",
    ),
    (
        "editor.action.detectIndentation",
        "Определить отступ по содержимому",
    ),
    (
        "editor.action.indentationToSpaces",
        "Преобразовать отступ в пробелы",
    ),
    (
        "editor.action.indentationToTabs",
        "Преобразовать отступ в табуляции",
    ),
    ("editor.foldAll", "Свернуть все"),
    ("editor.unfoldAll", "Развернуть все"),
    ("editor.toggleFold", "Переключить свертывание"),
    // Snippets
    ("editor.action.insertSnippet", "Вставить фрагмент кода"),
    ("workbench.action.openSnippets", "Настроить фрагменты кода"),
    // Selection
    ("editor.action.selectAll", "Выделить все"),
    ("expandLineSelection", "Расширить выделение строки"),
    ("editor.action.insertCursorAbove", "Добавить курсор выше"),
    ("editor.action.insertCursorBelow", "Добавить курсор ниже"),
    (
        "editor.action.addSelectionToNextFindMatch",
        "Добавить выделение в следующее найденное совпадение",
    ),
    (
        "editor.action.selectHighlights",
        "Выделить все вхождения найденного совпадения",
    ),
    ("editor.action.changeAll", "Изменить все вхождения"),
    ("editor.action.smartSelect.expand", "Расширить выделение"),
    ("editor.action.smartSelect.shrink", "Уменьшить выделение"),
    ("cursorUndo", "Отменить действие курсора"),
    (
        "editor.action.insertCursorAtEndOfEachLineSelected",
        "Добавить курсоры в концы строк",
    ),
    (
        "editor.action.moveSelectionToNextFindMatch",
        "Переместить последнее выделение в следующее найденное совпадение",
    ),
    (
        "editor.action.selectAllMatches",
        "Выделить все найденные совпадения",
    ),
    // Go
    ("glint.goTo", "Перейти к чему угодно..."),
    ("workbench.action.showCommands", "Показать все команды"),
    ("workbench.action.gotoLine", "Перейти к строке/столбцу..."),
    (
        "workbench.action.gotoSymbol",
        "Перейти к символу в редакторе...",
    ),
    (
        "workbench.action.showAllSymbols",
        "Перейти к символу в рабочей области...",
    ),
    ("editor.action.revealDefinition", "Перейти к определению"),
    ("editor.action.openLink", "Открыть ссылку"),
    ("editor.action.goToReferences", "Перейти к ссылкам"),
    ("editor.action.jumpToBracket", "Перейти к скобке"),
    (
        "editor.action.marker.nextInFiles",
        "Перейти к следующей проблеме в файлах",
    ),
    (
        "editor.action.marker.prevInFiles",
        "Перейти к предыдущей проблеме в файлах",
    ),
    ("editor.action.marker.next", "Перейти к следующей проблеме"),
    ("editor.action.marker.prev", "Перейти к предыдущей проблеме"),
    ("workbench.action.navigateBack", "Назад"),
    ("workbench.action.navigateForward", "Вперед"),
    ("workbench.action.nextEditor", "Открыть следующий редактор"),
    (
        "workbench.action.previousEditor",
        "Открыть предыдущий редактор",
    ),
    (
        "workbench.action.lastEditorInGroup",
        "Открыть последнюю вкладку",
    ),
    // View
    (
        "workbench.action.toggleSidebarVisibility",
        "Переключить левую панель",
    ),
    ("workbench.action.togglePanel", "Переключить нижнюю панель"),
    (
        "workbench.action.toggleAuxiliaryBar",
        "Переключить правую панель",
    ),
    ("workbench.view.explorer", "Фокус на файлах"),
    ("workbench.action.chat.open", "Открыть чат с агентом"),
    ("workbench.view.scm", "Фокус на Git"),
    ("workbench.view.extensions", "Показать расширения"),
    ("workbench.actions.view.problems", "Фокус на проблемах"),
    (
        "workbench.action.focusActiveEditorGroup",
        "Фокус на редакторе",
    ),
    ("workbench.action.splitEditor", "Разделить редактор"),
    ("workbench.action.reopenTextEditor", "Открыть как текст"),
    ("workbench.action.toggleEditorType", "Сменить вид редактора"),
    ("workbench.action.zoomIn", "Увеличить масштаб"),
    ("workbench.action.zoomOut", "Уменьшить масштаб"),
    ("workbench.action.zoomReset", "Сбросить масштаб"),
    (
        "workbench.action.editor.changeLanguageMode",
        "Изменить языковой режим",
    ),
    ("changeEditorIndentation", "Изменить отступ"),
    (
        "workbench.action.editor.changeEOL",
        "Изменить последовательность конца строки",
    ),
    (
        "workbench.action.editor.changeEncoding",
        "Изменить кодировку файла",
    ),
    (
        "editor.action.toggleWordWrap",
        "Переключить перенос по словам",
    ),
    (
        "workbench.action.toggleFullScreen",
        "Переключить полноэкранный режим",
    ),
    ("glint.toggleSmartMode", "Переключить умный режим"),
    ("glint.perf.record", "Записать производительность"),
    (
        "glint.crashReports.openFolder",
        "Открыть папку отчётов о сбоях",
    ),
    ("glint.showTools", "Инструменты..."),
    ("workbench.action.minimizeWindow", "Свернуть окно"),
    ("glint.maximizeIsland", "Развернуть панель"),
    ("glint.focusEditor", "Фокус на последнем редакторе"),
    ("glint.splitDown", "Разделить редактор вниз"),
    ("glint.showNotifications", "Показать уведомления"),
    ("glint.hideFocusedPanel", "Скрыть панель в фокусе"),
    ("glint.toggleAllPanels", "Скрыть или вернуть все панели"),
    (
        "glint.moveTabToLeftPanel",
        "Переместить вкладку в левую панель",
    ),
    (
        "glint.moveTabToBottomPanel",
        "Переместить вкладку в нижнюю панель",
    ),
    (
        "glint.moveTabToRightPanel",
        "Переместить вкладку в правую панель",
    ),
    (
        "glint.moveTabToEditor",
        "Переместить вкладку в область редактора",
    ),
    ("glint.agent.newChat", "Новый чат"),
    ("glint.agent.stop", "Остановить"),
    ("glint.agent.showUsage", "Показать лимиты использования"),
    // The Agents window.
    ("glint.agents.showChats", "Показать чаты"),
    ("glint.agents.openWindow", "Открыть окно агентов"),
    ("glint.agents.newChat", "Новый чат"),
    ("glint.agents.nextChat", "Следующий чат"),
    ("glint.agents.previousChat", "Предыдущий чат"),
    ("glint.agents.findChats", "Поиск по чатам"),
    // The project's main chat.
    ("glint.agents.showMainChat", "Показать главный чат"),
    (
        "glint.agents.startMainChatOver",
        "Начать главный чат заново…",
    ),
    ("glint.agents.openProjectMemory", "Открыть память проекта"),
    // profiles.
    ("glint.agent.profiles.open", "Профили"),
    ("glint.agent.profiles.add", "Добавить профиль"),
    // Other machines.
    ("glint.machines.show", "Показать машины"),
    ("glint.machines.add", "Добавить машину"),
    ("glint.machines.connect", "Подключить по коду"),
    ("glint.host.toggle", "Дать этот ПК агентам"),
    ("glint.host.pair", "Связать с Mac"),
    ("glint.machines.check", "Проверить"),
    ("glint.lsp.restart", "Перезапустить языковые серверы"),
    ("glint.agent.focusInput", "Фокус на поле сообщения"),
    ("glint.agent.attachFiles", "Добавить файлы или фото"),
    ("glint.agent.attachFolder", "Добавить папку"),
    ("glint.agent.dictate", "Диктовать"),
    // Find in a chat.
    ("glint.agent.find", "Найти в чате"),
    ("glint.agent.findNext", "Найти далее в чате"),
    ("glint.agent.findPrevious", "Найти ранее в чате"),
    ("glint.agent.closeFind", "Закрыть поиск в чате"),
    // Going back in a chat.
    ("glint.agent.editMessage", "Изменить сообщение"),
    ("glint.agent.rewind", "Вернуться к сообщению"),
    ("glint.agent.fork", "Ответвить чат отсюда"),
    // Continuing a chat in another agent.
    ("glint.agent.continueIn", "Продолжить в другом агенте…"),
    // Chats an agent starts.
    (
        "glint.agent.openParentChat",
        "Перейти к чату, который начал этот",
    ),
    // Questions beside a chat.
    ("glint.agent.sideQuestion", "Задать вопрос в стороне"),
    ("glint.agent.closeSideQuestion", "Закрыть вопрос в стороне"),
    // The chat's goal.
    ("glint.agent.clearGoal", "Снять цель"),
    ("glint.agent.foldGoal", "Свернуть цель"),
    ("glint.agent.keepGoal", "Не снимать цель"),
    ("glint.agent.resumeGoal", "Продолжить цель"),
    (
        "glint.agent.toggleGoal",
        "Показать цель целиком или свернуть",
    ),
    // Messages sent while a turn runs.
    (
        "glint.agent.sendOther",
        "Отправить иначе (в очередь или в текущий ход)",
    ),
    (
        "glint.agent.sendQueuedNow",
        "Отправить сообщение из очереди сейчас",
    ),
    (
        "glint.agent.editQueued",
        "Изменить последнее сообщение в очереди",
    ),
    // Following the agent through its files.
    ("glint.agent.toggleFollow", "Следовать за агентом"),
    // Search
    ("workbench.action.findInFiles", "Найти в файлах"),
    ("workbench.action.replaceInFiles", "Заменить в файлах"),
    ("toggleSearchCaseSensitive", "Переключить учет регистра"),
    ("toggleSearchWholeWord", "Переключить поиск слова целиком"),
    ("toggleSearchRegex", "Переключить регулярные выражения"),
    ("search.action.replaceAll", "Заменить все"),
    ("search.action.cancel", "Отменить поиск"),
    (
        "search.action.clearSearchResults",
        "Очистить результаты поиска",
    ),
    ("search.action.collapseSearchResults", "Свернуть все"),
    ("search.action.expandSearchResults", "Развернуть все"),
    // Terminal
    (
        "workbench.action.terminal.toggleTerminal",
        "Переключить терминал",
    ),
    ("workbench.action.terminal.focus", "Фокус на терминале"),
    ("workbench.action.terminal.new", "Новый терминал"),
    (
        "workbench.action.terminal.newWithProfile",
        "Создать новый терминал (с профилем)...",
    ),
    (
        "workbench.action.terminal.selectDefaultShell",
        "Выбрать профиль по умолчанию",
    ),
    (
        "workbench.action.terminal.copySelection",
        "Копировать выделенное",
    ),
    (
        "workbench.action.terminal.paste",
        "Вставить в активный терминал",
    ),
    ("workbench.action.terminal.clear", "Очистить"),
    ("workbench.action.terminal.selectAll", "Выделить все"),
    (
        "workbench.action.terminal.scrollToTop",
        "Прокрутить в начало",
    ),
    (
        "workbench.action.terminal.scrollToBottom",
        "Прокрутить в конец",
    ),
    // Preferences
    ("workbench.action.openSettings", "Открыть параметры"),
    (
        "workbench.action.openSettingsJson",
        "Открыть параметры пользователя (JSON)",
    ),
    (
        "workbench.action.openWorkspaceSettingsFile",
        "Открыть параметры проекта (JSON)",
    ),
    (
        "workbench.action.openGlobalKeybindings",
        "Открыть сочетания клавиш",
    ),
    (
        "workbench.action.openGlobalKeybindingsFile",
        "Открыть сочетания клавиш (JSON)",
    ),
    ("workbench.action.selectTheme", "Цветовая тема..."),
    ("glint.theme.selectBaseColor", "Базовый цвет темы..."),
    ("glint.theme.selectStyle", "Стиль темы..."),
    ("workbench.action.selectIconTheme", "Тема значков файлов..."),
    ("glint.theme.openFolder", "Открыть папку тем"),
    (
        "workbench.action.toggleLightDarkThemes",
        "Переключить светлую/темную тему",
    ),
    (
        "glint.selectKeymapPreset",
        "Выбрать набор сочетаний клавиш...",
    ),
    (
        "glint.importSettings",
        "Импортировать параметры из другого редактора...",
    ),
    (
        "glint.trustWorkspace",
        "Доверять этой папке (запускать ее git-хуки и фильтры)",
    ),
    (
        "workbench.action.configureLocale",
        "Настроить язык интерфейса",
    ),
    // Extensions and the tools Glint installs
    ("glint.extensions.showTools", "Показать инструменты"),
    ("glint.tools.install", "Установить инструмент"),
    ("glint.tools.update", "Обновить инструмент"),
    ("glint.tools.uninstall", "Удалить инструмент"),
    // Glint's own extensions
    (
        "workbench.extensions.action.installExtensionFromLocation",
        "Установить расширение из папки...",
    ),
    (
        "workbench.extensions.uninstallExtension",
        "Удалить расширение",
    ),
    ("glint.extensions.disable", "Отключить расширение"),
    ("glint.extensions.enable", "Включить расширение"),
    ("glint.extensions.retryDownload", "Повторить загрузку"),
    ("glint.extensions.retryView", "Показать файл ещё раз"),
    (
        "glint.extensions.openPanelSource",
        "Открыть источник строки панели",
    ),
    (
        "glint.extensions.refreshPanel",
        "Обновить панель расширения",
    ),
    (
        "glint.extensions.undoPanelReply",
        "Отменить отправку ответа из панели",
    ),
    (
        "glint.extensions.nodeInstallGuide",
        "Как установить Node.js",
    ),
    // Glint's extension store
    ("glint.extensions.showStore", "Показать магазин расширений"),
    (
        "workbench.extensions.installExtension",
        "Установить расширение",
    ),
    ("glint.extensions.update", "Обновить расширение"),
    (
        "workbench.extensions.action.checkForUpdates",
        "Проверить обновления расширений",
    ),
    (
        "workbench.extensions.action.updateAllExtensions",
        "Обновить все расширения",
    ),
    (
        "glint.extensions.stopInstall",
        "Остановить установку расширения",
    ),
    (
        "glint.extensions.retryStore",
        "Снова обратиться к магазину расширений",
    ),
    (
        "glint.extensions.ignoreRecommendation",
        "Больше не предлагать это расширение",
    ),
    // The store's sign-in and reviews
    ("glint.extensions.signIn", "Войти в магазин расширений"),
    ("glint.extensions.signOut", "Выйти из магазина расширений"),
    ("glint.extensions.writeReview", "Написать отзыв"),
    ("glint.extensions.showReviews", "Показать отзывы"),
    ("glint.extensions.deleteReview", "Удалить свой отзыв"),
    ("glint.extensions.reportReview", "Пожаловаться на отзыв"),
    (
        "glint.extensions.retryReview",
        "Снова прочитать или отправить отзыв",
    ),
    ("glint.extensions.moreReviews", "Показать ещё отзывы"),
    (
        "workbench.extensions.action.showInstalledExtensions",
        "Показать установленные расширения",
    ),
    (
        "workbench.extensions.action.showEnabledExtensions",
        "Показать включённые расширения",
    ),
    (
        "workbench.extensions.action.showDisabledExtensions",
        "Показать отключённые расширения",
    ),
    (
        "workbench.extensions.action.extensionUpdates",
        "Показать обновления расширений",
    ),
    (
        "workbench.extensions.action.clearExtensionsSearchResults",
        "Очистить поиск расширений",
    ),
    (
        "workbench.extensions.action.installExtensions",
        "Установить из Open VSX...",
    ),
    (
        "workbench.extensions.action.installVSIX",
        "Установить из VSIX...",
    ),
    // Help
    ("glint.showWelcome", "Добро пожаловать"),
    ("workbench.action.showAboutDialog", "О программе"),
    ("update.checkForUpdate", "Проверить наличие обновлений..."),
    ("update.restartToUpdate", "Перезапустить для обновления"),
    (
        "update.showCurrentReleaseNotes",
        "Показать заметки о выпуске",
    ),
    ("glint.showOnboarding", "Начало работы"),
    // Markdown
    ("markdown.showPreview", "Открыть предпросмотр"),
    ("markdown.showPreviewToSide", "Открыть предпросмотр сбоку"),
    (
        "markdown.showLockedPreviewToSide",
        "Открыть закрепленный предпросмотр сбоку",
    ),
    ("markdown.showSource", "Показать исходный текст"),
    (
        "markdown.preview.toggleLock",
        "Переключить закрепление предпросмотра",
    ),
    // GitHub
    ("glint.github.showActions", "Показать Actions"),
    ("glint.github.signIn", "Войти…"),
    ("glint.github.signOut", "Выйти"),
    ("glint.github.refreshActions", "Обновить Actions"),
    ("glint.github.openInBrowser", "Открыть Actions на GitHub"),
    // GitHub Actions: starting a run
    ("glint.github.runWorkflow", "Запустить рабочий процесс…"),
    // Files
    ("glint.revealInFiles", "Показать активный файл в «Файлах»"),
    ("explorer.newFile", "Создать файл..."),
    ("explorer.newFolder", "Создать папку..."),
    ("renameFile", "Переименовать..."),
    ("moveFileToTrash", "Переместить в корзину"),
    ("deleteFile", "Удалить навсегда"),
    ("revealFileInOS", "Показать в Finder"),
    ("copyFilePath", "Копировать путь"),
    ("copyRelativeFilePath", "Копировать относительный путь"),
    ("filesExplorer.cut", "Вырезать"),
    ("filesExplorer.copy", "Копировать"),
    ("filesExplorer.paste", "Вставить"),
    ("filesExplorer.cancelCut", "Отменить вырезание"),
    (
        "workbench.files.action.collapseExplorerFolders",
        "Свернуть папки",
    ),
    ("workbench.files.action.refreshFilesExplorer", "Обновить"),
    // Git
    ("glint.showBranches", "Ветки..."),
    ("git.commit", "Зафиксировать"),
    (
        "glint.git.generateCommitMessage",
        "Написать сообщение коммита",
    ),
    ("git.stage", "Проиндексировать изменения"),
    ("git.unstage", "Отменить индексирование изменений"),
    ("git.stageAll", "Проиндексировать все изменения"),
    ("git.unstageAll", "Отменить индексирование всех изменений"),
    ("git.clean", "Отменить изменения..."),
    ("git.sync", "Синхронизировать"),
    ("git.push", "Отправить"),
    ("git.pull", "Вытянуть"),
    ("git.fetch", "Получить"),
    ("git.clone", "Клонировать"),
    ("git.viewFileHistory", "Открыть историю файла"),
    (
        "git.blame.toggleEditorDecoration",
        "Переключить пометку Git Blame в редакторе",
    ),
    (
        "git.blame.toggleStatusBarItem",
        "Переключить Git Blame в строке состояния",
    ),
    ("errorLens.toggle", "Переключить"),
    (
        "workbench.scm.action.graph.pickHistoryItemRefs",
        "Выбрать ветки для отображения в истории...",
    ),
    (
        "workbench.scm.action.graph.revealCurrentHistoryItem",
        "Перейти к текущей фиксации в истории",
    ),
    ("git.checkout", "Извлечь в..."),
    ("git.branch", "Создать ветку..."),
    ("git.branchFrom", "Создать ветку из..."),
    ("git.checkoutDetached", "Извлечь в (отсоединенный HEAD)..."),
    ("git.stash", "Спрятать"),
    ("git.stashPop", "Достать последнее спрятанное"),
    ("git.refresh", "Обновить"),
    ("git.commitAmendToggle", "Переключить исправление фиксации"),
    ("git.commitAll", "Зафиксировать все"),
    ("git.undoCommit", "Отменить последнюю фиксацию"),
    ("git.cleanAll", "Отменить все изменения..."),
    ("git.stashApplyLatest", "Применить последнее спрятанное"),
    (
        "git.stageSelectedRanges",
        "Проиндексировать выделенные диапазоны",
    ),
    (
        "git.revertSelectedRanges",
        "Отменить изменения в выделенных диапазонах",
    ),
    // Structure
    ("outline.followCursor", "Переключить следование за курсором"),
    ("outline.collapse", "Свернуть все"),
    ("outline.expand", "Развернуть все"),
    ("outline.focusFilter", "Фильтр символов"),
    // Agent
    ("glint.agent.claude", "Claude"),
    ("glint.agent.codex", "Codex"),
    ("glint.agent.cursor", "Cursor"),
    ("glint.agent.showAgents", "Показать агентов"),
    ("glint.agent.addAgent", "Добавить агента…"),
    // MCP
    ("glint.mcp.showServers", "Показать серверы"),
    ("glint.mcp.addServer", "Добавить сервер…"),
    ("glint.mcp.importServers", "Импортировать серверы…"),
    (
        "glint.mcp.resetProjectChoices",
        "Сбросить ответы о серверах проекта",
    ),
    ("glint.mcp.signIn", "Войти"),
    ("glint.mcp.useToken", "Использовать токен…"),
    ("glint.mcp.signOut", "Выйти"),
    ("glint.mcp.allowProjectServer", "Разрешить сервер проекта"),
    ("glint.mcp.denyProjectServer", "Не разрешать сервер проекта"),
    (
        "glint.mcp.toggleForChat",
        "Включить или выключить сервер в чате",
    ),
    ("glint.mcp.removeServer", "Удалить сервер"),
    ("glint.mcp.editServer", "Изменить сервер в settings.json"),
    ("glint.mcp.showStore", "Обзор коннекторов"),
    ("glint.mcp.installConnector", "Установить коннектор"),
    ("glint.mcp.showRegistry", "Обзор MCP Registry"),
    (
        "glint.mcp.installFromRegistry",
        "Установить из MCP Registry",
    ),
    ("glint.mcp.retryRegistry", "Повторить запрос к MCP Registry"),
    ("glint.agent.newWorktreeChat", "Новый чат в рабочем дереве"),
    ("glint.agent.newTerminalChat", "Новый чат в терминале"),
    (
        "glint.agent.toggleUltracode",
        "Включить или выключить Ultracode",
    ),
    ("glint.agent.stopWorkflow", "Остановить Workflow"),
    ("glint.agent.reviewWorktree", "Просмотреть изменения чата"),
    ("glint.agent.newMachineChat", "Новый чат на другой машине"),
    ("glint.agent.newRuns", "Новый чат с несколькими агентами"),
    ("glint.agent.compareRuns", "Сравнить запуски"),
    (
        "glint.agent.runWorktreeSetup",
        "Запустить настройку рабочего дерева",
    ),
    ("glint.agent.mergeWorktree", "Слить рабочее дерево чата…"),
    ("glint.agent.removeWorktree", "Удалить рабочее дерево чата…"),
    (
        "glint.agent.openWorktreeInNewWindow",
        "Открыть рабочее дерево чата в новом окне",
    ),
    (
        "glint.agent.revealWorktree",
        "Показать рабочее дерево чата в Finder",
    ),
    ("glint.agent.openPullRequest", "Открыть pull request…"),
    ("glint.agent.pushToPullRequest", "Отправить в pull request"),
    (
        "glint.agent.viewPullRequest",
        "Открыть pull request на GitHub",
    ),
    // The pull request's checks.
    ("glint.agent.fixChecks", "Исправить CI"),
    (
        "glint.agent.toggleAutoFix",
        "Включить или выключить автоисправление CI",
    ),
    (
        "glint.agent.mergePullRequest",
        "Влить pull request, когда проверки пройдут…",
    ),
    ("glint.agent.cancelAutoMerge", "Отменить автослияние"),
    // Lint
    (
        "glint.lint.fixAll",
        "Исправить все автоматически исправимые проблемы",
    ),
    ("glint.lint.run", "Запустить линтеры"),
    // Problems
    ("problems.action.collapseAll", "Свернуть все"),
    ("problems.action.expandAll", "Развернуть все"),
    ("problems.action.focusFilter", "Фокус на фильтре"),
    ("problems.action.copyMessage", "Копировать сообщение"),
    // Diff
    (
        "workbench.action.compareEditor.nextChange",
        "Следующее изменение",
    ),
    (
        "workbench.action.compareEditor.previousChange",
        "Предыдущее изменение",
    ),
    (
        "toggle.diff.renderSideBySide",
        "Переключить: в одной колонке / рядом",
    ),
    (
        "diffEditor.showAllUnchanged",
        "Показать все неизмененные области",
    ),
    // Comments on changed lines
    ("glint.review.addComment", "Прокомментировать строку"),
    ("glint.review.sendComments", "Отправить комментарии"),
    ("glint.review.discardComments", "Отбросить комментарии"),
    // Find Issues
    ("glint.review.findIssues", "Найти проблемы"),
    ("glint.review.fixAllFindings", "Исправить все проблемы"),
    ("glint.review.nextFinding", "Перейти к следующей проблеме"),
    (
        "glint.review.previousFinding",
        "Перейти к предыдущей проблеме",
    ),
    // Preview
    ("glint.preview.start", "Запустить dev-сервер…"),
    ("glint.preview.stop", "Остановить dev-сервер…"),
    ("glint.preview.restart", "Перезапустить dev-сервер…"),
    ("glint.preview.openInBrowser", "Открыть в браузере"),
    ("glint.preview.setUp", "Настроить с агентом"),
    // Work
    ("glint.work.focus", "Фокус на списке"),
    ("glint.work.showTask", "Показать задачу"),
    ("glint.work.makeTaskFromChat", "Сделать задачей чат"),
    ("glint.work.linkChat", "Привязать чат к задаче…"),
    ("glint.work.unlinkChat", "Отвязать чат от задачи"),
    ("glint.work.openTaskFile", "Открыть task.md"),
    ("glint.work.openBoard", "Открыть доску"),
    ("glint.work.newTask", "Новая задача…"),
    ("glint.work.moveToNextStage", "На следующую стадию"),
    ("glint.work.moveToPreviousStage", "На предыдущую стадию"),
    ("glint.work.moveUp", "Карточку выше"),
    ("glint.work.moveDown", "Карточку ниже"),
    ("glint.work.filterWaiting", "Только ждущие вас"),
    (
        "glint.work.groupBy",
        "Группировать список: чей ход или стадия",
    ),
    ("glint.work.approvePlan", "Одобрить план"),
    ("glint.work.backToResearch", "Вернуть в ресерч"),
    ("glint.work.mergeTask", "Влить задачу"),
    ("glint.work.sendBack", "Вернуть агенту"),
    ("glint.work.startTask", "Запустить задачу"),
    ("glint.work.keepAllLessons", "Оставить все уроки"),
    ("glint.work.chooseMachine", "Запустить задачу на…"),
    ("glint.work.moveTask", "Перенести задачу на…"),
    (
        "glint.work.moveFindingToTask",
        "Перенести находку в задачу для QA",
    ),
    ("glint.work.stopTask", "Остановить задачу"),
    (
        "glint.work.startLoop",
        "Работать, пока не пройдёт проверка…",
    ),
    ("glint.work.checkNow", "Запустить проверку лупа"),
    ("glint.work.turnLoopOff", "Выключить луп"),
    ("glint.work.fixTask", "Починить упавший шаг"),
    ("glint.work.retryStep", "Повторить упавший шаг"),
    ("glint.work.openFixer", "Открыть чат починки"),
    ("glint.work.restoreTasks", "Восстановить задачи"),
    ("glint.work.convertTasks", "Перенести задачи в новый формат"),
    (
        "glint.work.moveTasksIntoGlint",
        "Перенести задачи в .glint/tasks",
    ),
    ("glint.work.keepTasksFolder", "Оставить задачи в tasks/"),
    (
        "glint.work.removeDoneWorktrees",
        "Удалить рабочие деревья готовых задач",
    ),
    ("glint.work.setStage", "Изменить этап…"),
    ("glint.work.connectYouTrack", "Подключить YouTrack…"),
    ("glint.work.disconnectYouTrack", "Отключить YouTrack"),
    ("glint.work.takeFromYouTrack", "Взять из YouTrack…"),
    ("glint.work.updateFromYouTrack", "Обновить из YouTrack"),
    ("glint.work.importSpecs", "Завести задачи из спек"),
    ("glint.work.runNow", "Запустить по расписанию сейчас"),
    ("glint.work.pauseSchedule", "Приостановить расписание"),
    ("glint.work.resumeSchedule", "Возобновить расписание"),
    ("glint.work.makeRecurring", "Сделать повторяющейся…"),
    ("glint.work.openLessons", "Открыть уроки"),
];

/// `(command id, its English title on Windows or Linux, Russian)`: the titles that
/// name a part of the system there (`glint_settings::commands::platform_title`).
pub(crate) const PLATFORM_TITLES: &[(&str, &str, &str)] = &[
    (
        "revealFileInOS",
        "Reveal in File Explorer",
        "Показать в проводнике",
    ),
    (
        "revealFileInOS",
        "Open Containing Folder",
        "Открыть содержащую папку",
    ),
    (
        "moveFileToTrash",
        "Move to Recycle Bin",
        "Переместить в корзину",
    ),
    ("workbench.action.quit", "Exit", "Выход"),
    (
        "glint.agent.revealWorktree",
        "Reveal the Chat's Worktree in File Explorer",
        "Показать рабочее дерево чата в проводнике",
    ),
    (
        "glint.agent.revealWorktree",
        "Open the Containing Folder of the Chat's Worktree",
        "Открыть папку с рабочим деревом чата",
    ),
];
