#include <cstdint>
#include <cstring>
#include <vector>

#include <QAction>
#include <QComboBox>
#include <QDialog>
#include <QDoubleSpinBox>
#include <QFileDialog>
#include <QFrame>
#include <QGridLayout>
#include <QHBoxLayout>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPushButton>
#include <QScrollArea>
#include <QStackedWidget>
#include <QTextEdit>
#include <QTimer>
#include <QVBoxLayout>
#include <QWidget>

extern "C" {
uint64_t gt_bridge_revision();
char *gt_bridge_snapshot_json();
void gt_bridge_free_string(char *ptr);
void gt_bridge_toggle_in_out(uint64_t id);
void gt_bridge_play_in(uint64_t id);
void gt_bridge_play_out(uint64_t id);
void gt_bridge_play_storyboard(uint64_t id, size_t index);
void gt_bridge_set_channel(uint64_t id, uint8_t channel);
void gt_bridge_reload(uint64_t id);
void gt_bridge_open_properties(uint64_t id);
void gt_bridge_edit_text(uint64_t id, const char *key, const char *text);
void gt_bridge_set_countdown(uint64_t id, const char *key, double duration_secs, const char *format);
void gt_bridge_control_countdown(uint64_t id, const char *key, int32_t action);
void gt_bridge_add_gtzip_source(const char *path);
}

namespace {

struct StoryboardInfo {
    size_t index = 0;
    QString id;
    QString label;
    bool selected = false;
};

struct FieldInfo {
    QString key;
    QString name;
    QString text;
};

struct SourceItem {
    uint64_t id = 0;
    QString name;
    QString file;
    uint8_t channel = 0;
    bool active = false;
    std::vector<StoryboardInfo> storyboards;
    std::vector<FieldInfo> fields;
};

std::vector<SourceItem> fetch_items() {
    std::vector<SourceItem> items;
    char *raw = gt_bridge_snapshot_json();
    if (!raw) return items;
    QByteArray bytes(raw);
    gt_bridge_free_string(raw);

    QJsonDocument doc = QJsonDocument::fromJson(bytes);
    if (!doc.isArray()) return items;
    for (const QJsonValue &val : doc.array()) {
        if (!val.isObject()) continue;
        QJsonObject obj = val.toObject();
        SourceItem item;
        item.id = static_cast<uint64_t>(obj.value("id").toDouble(0));
        item.name = obj.value("name").toString("GT Title");
        item.file = obj.value("file").toString();
        item.channel = static_cast<uint8_t>(obj.value("channel").toInt(0));
        item.active = obj.value("active").toBool(false);
        for (const QJsonValue &sbVal : obj.value("storyboards").toArray()) {
            QJsonObject sbObj = sbVal.toObject();
            StoryboardInfo sb;
            sb.index = static_cast<size_t>(sbObj.value("index").toInt(0));
            sb.id = sbObj.value("id").toString();
            sb.label = sbObj.value("label").toString();
            sb.selected = sbObj.value("selected").toBool(false);
            item.storyboards.push_back(sb);
        }
        for (const QJsonValue &fVal : obj.value("fields").toArray()) {
            QJsonObject fObj = fVal.toObject();
            FieldInfo f;
            f.key = fObj.value("key").toString();
            f.name = fObj.value("name").toString();
            f.text = fObj.value("text").toString();
            item.fields.push_back(f);
        }
        items.push_back(std::move(item));
    }
    return items;
}

QString channel_label(uint8_t ch) {
    if (ch >= 1 && ch <= 4) {
        return QString("O%1").arg(ch);
    }
    return QString("--");
}

void open_edit_dialog(QWidget *parent, const SourceItem &item) {
    auto *dlg = new QDialog(parent);
    dlg->setAttribute(Qt::WA_DeleteOnClose);
    dlg->setWindowTitle(QString("Edit: %1").arg(item.name));
    dlg->setMinimumWidth(460);
    dlg->setStyleSheet(
        "QDialog { background: #141c28; color: #e2e8f0; }"
        "QLabel { color: #cbd5e1; font-weight: 600; }"
        "QLineEdit, QTextEdit, QDoubleSpinBox { background: #0f1722; color: #f8fafc; "
        "border: 1px solid #334155; border-radius: 4px; padding: 4px 6px; }"
        "QPushButton { background: #1e293b; color: #f8fafc; border: 1px solid #334155; "
        "border-radius: 4px; padding: 5px 10px; }"
        "QPushButton:hover { background: #2d3c52; }"
    );

    auto *root = new QVBoxLayout(dlg);
    auto *scroll = new QScrollArea(dlg);
    scroll->setWidgetResizable(true);
    scroll->setFrameShape(QFrame::NoFrame);
    auto *container = new QWidget(scroll);
    auto *layout = new QVBoxLayout(container);

    if (item.fields.empty()) {
        auto *empty = new QLabel("This title has no editable TextBlocks.", container);
        layout->addWidget(empty);
    } else {
        for (const FieldInfo &field : item.fields) {
            auto *box = new QFrame(container);
            box->setStyleSheet("QFrame { background: #1a2434; border: 1px solid #2a394e; border-radius: 6px; }");
            auto *boxLayout = new QVBoxLayout(box);
            boxLayout->setContentsMargins(10, 8, 10, 8);

            QString title = field.name.isEmpty() ? field.key : field.name;
            auto *lbl = new QLabel(title, box);
            lbl->setStyleSheet("border: none;");
            boxLayout->addWidget(lbl);

            auto *edit = new QLineEdit(field.text, box);
            edit->setPlaceholderText("Text or {0:HH:mm:ss} / {0:3:00 PM|HH:mm:ss}");
            boxLayout->addWidget(edit);

            auto *btnRow = new QHBoxLayout();
            auto *applyBtn = new QPushButton("Apply Text", box);
            applyBtn->setStyleSheet("QPushButton { background: #10b981; border: none; color: #06281e; font-weight: 700; }");
            uint64_t sourceId = item.id;
            QString fieldKey = field.key;
            QObject::connect(applyBtn, &QPushButton::clicked, [sourceId, fieldKey, edit]() {
                QByteArray k = fieldKey.toUtf8();
                QByteArray t = edit->text().toUtf8();
                gt_bridge_edit_text(sourceId, k.constData(), t.constData());
            });
            QObject::connect(edit, &QLineEdit::returnPressed, [applyBtn]() { applyBtn->click(); });
            btnRow->addWidget(applyBtn);

            auto *durSpin = new QDoubleSpinBox(box);
            durSpin->setRange(0.0, 86400.0);
            durSpin->setValue(60.0);
            durSpin->setSuffix(" s");
            durSpin->setDecimals(0);
            durSpin->setFixedWidth(78);
            btnRow->addWidget(durSpin);

            auto *fmtEdit = new QLineEdit("mm:ss", box);
            fmtEdit->setFixedWidth(72);
            fmtEdit->setToolTip("Countdown format (e.g. mm:ss or HH:mm:ss)");
            btnRow->addWidget(fmtEdit);

            auto *startBtn = new QPushButton("Start", box);
            auto *pauseBtn = new QPushButton("Pause", box);
            auto *resetBtn = new QPushButton("Reset", box);
            QObject::connect(startBtn, &QPushButton::clicked, [sourceId, fieldKey, durSpin, fmtEdit]() {
                QByteArray k = fieldKey.toUtf8();
                QByteArray f = fmtEdit->text().toUtf8();
                gt_bridge_set_countdown(sourceId, k.constData(), durSpin->value(), f.constData());
                gt_bridge_control_countdown(sourceId, k.constData(), 1);
            });
            QObject::connect(pauseBtn, &QPushButton::clicked, [sourceId, fieldKey]() {
                QByteArray k = fieldKey.toUtf8();
                gt_bridge_control_countdown(sourceId, k.constData(), 2);
            });
            QObject::connect(resetBtn, &QPushButton::clicked, [sourceId, fieldKey, durSpin, fmtEdit]() {
                QByteArray k = fieldKey.toUtf8();
                QByteArray f = fmtEdit->text().toUtf8();
                gt_bridge_set_countdown(sourceId, k.constData(), durSpin->value(), f.constData());
                gt_bridge_control_countdown(sourceId, k.constData(), 0);
            });
            btnRow->addWidget(startBtn);
            btnRow->addWidget(pauseBtn);
            btnRow->addWidget(resetBtn);
            boxLayout->addLayout(btnRow);

            layout->addWidget(box);
        }
    }
    layout->addStretch();
    scroll->setWidget(container);
    root->addWidget(scroll);

    auto *closeRow = new QHBoxLayout();
    closeRow->addStretch();
    auto *closeBtn = new QPushButton("Close", dlg);
    QObject::connect(closeBtn, &QPushButton::clicked, dlg, &QDialog::accept);
    closeRow->addWidget(closeBtn);
    root->addLayout(closeRow);

    dlg->show();
}

void show_card_menu(QWidget *parent, const QPoint &globalPos, const SourceItem &item) {
    QMenu menu(parent);
    menu.setStyleSheet(
        "QMenu { background: #182231; color: #e2e8f0; border: 1px solid #334155; padding: 4px; }"
        "QMenu::item { padding: 5px 18px; border-radius: 3px; }"
        "QMenu::item:selected { background: #2563eb; color: #ffffff; }"
    );

    uint64_t sourceId = item.id;

    if (!item.storyboards.empty()) {
        QMenu *pagesMenu = menu.addMenu("Pages / Storyboards");
        pagesMenu->setStyleSheet(menu.styleSheet());
        for (const StoryboardInfo &sb : item.storyboards) {
            QString label = sb.label.isEmpty() ? sb.id : sb.label;
            QAction *act = pagesMenu->addAction(label);
            act->setCheckable(true);
            act->setChecked(sb.selected);
            size_t idx = sb.index;
            QObject::connect(act, &QAction::triggered, [sourceId, idx]() {
                gt_bridge_play_storyboard(sourceId, idx);
            });
        }
        menu.addSeparator();
    }

    QAction *inAct = menu.addAction("Transition In");
    QObject::connect(inAct, &QAction::triggered, [sourceId]() { gt_bridge_play_in(sourceId); });
    QAction *outAct = menu.addAction("Transition Out");
    QObject::connect(outAct, &QAction::triggered, [sourceId]() { gt_bridge_play_out(sourceId); });

    menu.addSeparator();
    QAction *editAct = menu.addAction("Edit Text && Countdown...");
    SourceItem copy = item;
    QObject::connect(editAct, &QAction::triggered, [parent, copy]() {
        open_edit_dialog(parent, copy);
    });

    QMenu *chanMenu = menu.addMenu("Overlay Channel");
    chanMenu->setStyleSheet(menu.styleSheet());
    for (uint8_t ch = 0; ch <= 4; ++ch) {
        QString label = ch == 0 ? QString("None") : QString("O%1").arg(ch);
        QAction *act = chanMenu->addAction(label);
        act->setCheckable(true);
        act->setChecked(item.channel == ch);
        QObject::connect(act, &QAction::triggered, [sourceId, ch]() {
            gt_bridge_set_channel(sourceId, ch);
        });
    }

    menu.addSeparator();
    QAction *reloadAct = menu.addAction("Reload File");
    QObject::connect(reloadAct, &QAction::triggered, [sourceId]() { gt_bridge_reload(sourceId); });
    QAction *propsAct = menu.addAction("OBS Properties...");
    QObject::connect(propsAct, &QAction::triggered, [sourceId]() {
        gt_bridge_open_properties(sourceId);
    });

    menu.exec(globalPos);
}

struct DockState {
    QWidget *root = nullptr;
    QLabel *countLabel = nullptr;
    QLineEdit *searchEdit = nullptr;
    QGridLayout *cardsLayout = nullptr;
    QWidget *cardsContainer = nullptr;
    QPushButton *gridBtn = nullptr;
    QPushButton *listBtn = nullptr;
    bool gridMode = true;
    uint64_t lastRevision = 0;
    std::vector<SourceItem> items;
};

void rebuild_cards(DockState *state) {
    while (QLayoutItem *child = state->cardsLayout->takeAt(0)) {
        if (QWidget *w = child->widget()) {
            w->deleteLater();
        }
        delete child;
    }

    QString filter = state->searchEdit->text().trimmed();
    std::vector<const SourceItem *> visible;
    for (const SourceItem &item : state->items) {
        if (filter.isEmpty() || item.name.contains(filter, Qt::CaseInsensitive)) {
            visible.push_back(&item);
        }
    }

    state->countLabel->setText(QString("GT Items (%1)").arg(visible.size()));

    if (visible.empty()) {
        auto *empty = new QLabel(
            state->items.empty()
                ? "No GT Title sources yet.\nClick File -> Add GT Title to load a .gtzip."
                : "No matching GT Title sources.",
            state->cardsContainer);
        empty->setAlignment(Qt::AlignCenter);
        empty->setStyleSheet("color: #64748b; padding: 24px;");
        state->cardsLayout->addWidget(empty, 0, 0);
        return;
    }

    int availW = state->cardsContainer->width();
    int cols = 1;
    if (state->gridMode) {
        if (availW >= 420) {
            cols = 3;
        } else if (availW >= 270) {
            cols = 2;
        }
    }
    for (size_t i = 0; i < visible.size(); ++i) {
        const SourceItem &item = *visible[i];
        SourceItem itemCopy = item;

        auto *card = new QFrame(state->cardsContainer);
        card->setContextMenuPolicy(Qt::CustomContextMenu);
        card->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Fixed);
        QString accent = item.active ? "#10b981" : "#3b82f6";
        card->setStyleSheet(QString(
            "QFrame { background: #182231; border: 1px solid #263549; "
            "border-left: 3px solid %1; border-radius: 5px; }"
            "QFrame:hover { border-color: #3b4f6b; border-left: 3px solid %1; }"
        ).arg(accent));

        auto *cardLayout = new QVBoxLayout(card);
        cardLayout->setContentsMargins(7, 5, 6, 6);
        cardLayout->setSpacing(4);

        auto *topRow = new QHBoxLayout();
        topRow->setSpacing(2);
        auto *titleLbl = new QLabel(item.name, card);
        titleLbl->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        titleLbl->setStyleSheet("border: none; color: #e2e8f0; font-weight: 600; font-size: 11px;");
        topRow->addWidget(titleLbl, 1);

        auto *menuBtn = new QPushButton("\xE2\x8B\xAE", card);
        menuBtn->setFixedSize(20, 20);
        menuBtn->setStyleSheet(
            "QPushButton { background: transparent; border: none; padding: 0px; color: #94a3b8; font-size: 13px; }"
            "QPushButton:hover { color: #f8fafc; background: #263549; border-radius: 3px; }"
        );
        QWidget *dockRoot = state->root;
        QObject::connect(menuBtn, &QPushButton::clicked, [dockRoot, menuBtn, itemCopy]() {
            show_card_menu(dockRoot, menuBtn->mapToGlobal(QPoint(0, menuBtn->height())), itemCopy);
        });
        QObject::connect(card, &QWidget::customContextMenuRequested, [dockRoot, card, itemCopy](const QPoint &pt) {
            show_card_menu(dockRoot, card->mapToGlobal(pt), itemCopy);
        });
        topRow->addWidget(menuBtn);
        cardLayout->addLayout(topRow);

        auto *btnRow = new QHBoxLayout();
        btnRow->setSpacing(4);

        auto *inBtn = new QPushButton(item.active ? "\xE2\x96\xA0 OUT" : "\xE2\x96\xB6 IN", card);
        inBtn->setFixedHeight(24);
        if (item.active) {
            inBtn->setStyleSheet(
                "QPushButton { background: #dc2626; color: #ffffff; border: none; padding: 0px 6px; "
                "border-radius: 4px; font-weight: 700; font-size: 11px; }"
                "QPushButton:hover { background: #ef4444; }"
            );
        } else {
            inBtn->setStyleSheet(
                "QPushButton { background: #10b981; color: #ffffff; border: none; padding: 0px 6px; "
                "border-radius: 4px; font-weight: 700; font-size: 11px; }"
                "QPushButton:hover { background: #059669; }"
            );
        }
        uint64_t sourceId = item.id;
        QObject::connect(inBtn, &QPushButton::clicked, [sourceId]() {
            gt_bridge_toggle_in_out(sourceId);
        });
        btnRow->addWidget(inBtn, 1);

        auto *chBtn = new QPushButton(channel_label(item.channel), card);
        chBtn->setFixedSize(30, 24);
        chBtn->setToolTip("Click to cycle Overlay Channel (O1-O4)");
        chBtn->setStyleSheet(
            "QPushButton { background: #0f1722; color: #cbd5e1; border: 1px solid #334155; padding: 0px; "
            "border-radius: 4px; font-weight: 600; font-size: 10px; }"
            "QPushButton:hover { border-color: #60a5fa; color: #ffffff; }"
        );
        uint8_t nextCh = (item.channel + 1) % 5;
        QObject::connect(chBtn, &QPushButton::clicked, [sourceId, nextCh]() {
            gt_bridge_set_channel(sourceId, nextCh);
        });
        btnRow->addWidget(chBtn);

        cardLayout->addLayout(btnRow);

        int row = static_cast<int>(i) / cols;
        int col = static_cast<int>(i) % cols;
        state->cardsLayout->addWidget(card, row, col);
    }
    state->cardsLayout->setRowStretch(static_cast<int>(visible.size()) / cols + 1, 1);
}

void refresh_if_changed(DockState *state, bool force) {
    uint64_t rev = gt_bridge_revision();
    if (!force && rev == state->lastRevision) {
        return;
    }
    state->lastRevision = rev;
    state->items = fetch_items();
    rebuild_cards(state);
}

} // namespace

extern "C" void *gt_dock_create(void *parent_ptr) {
    auto *parent = static_cast<QWidget *>(parent_ptr);
    auto *root = new QWidget(parent);
    root->setObjectName("gt_title_controller_widget");
    root->setMinimumWidth(150);
    root->setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Preferred);
    root->setStyleSheet(
        "QWidget#gt_title_controller_widget { background: #0f1722; color: #e2e8f0; }"
        "QScrollArea { background: transparent; border: none; }"
    );

    auto *state = new DockState();
    state->root = root;
    QObject::connect(root, &QObject::destroyed, [state]() { delete state; });

    auto *mainLayout = new QVBoxLayout(root);
    mainLayout->setContentsMargins(6, 6, 6, 6);
    mainLayout->setSpacing(5);

    // Top bar: File, Controller, Data Sources
    auto *topBar = new QHBoxLayout();
    topBar->setSpacing(4);

    QString tabStyle =
        "QPushButton { background: #182231; color: #cbd5e1; border: 1px solid #2a394e; "
        "border-radius: 4px; padding: 3px 7px; font-weight: 600; font-size: 11px; }"
        "QPushButton:hover { background: #223044; color: #ffffff; }"
        "QPushButton:checked { background: #1e3a5f; border-color: #3b82f6; color: #ffffff; }";

    auto *fileBtn = new QPushButton("File \xE2\x96\xBE", root);
    fileBtn->setStyleSheet(tabStyle);
    QObject::connect(fileBtn, &QPushButton::clicked, [root, fileBtn, state]() {
        QMenu menu(root);
        menu.setStyleSheet(
            "QMenu { background: #182231; color: #e2e8f0; border: 1px solid #334155; padding: 4px; }"
            "QMenu::item { padding: 6px 16px; }"
            "QMenu::item:selected { background: #2563eb; }"
        );
        QAction *addAct = menu.addAction("Add GT Title (.gtzip / .gtxml)...");
        QObject::connect(addAct, &QAction::triggered, [root, state]() {
            QString path = QFileDialog::getOpenFileName(
                root, "Open GT Title", QString(), "GT Title (*.gtzip *.gtxml)");
            if (!path.isEmpty()) {
                QByteArray utf8 = path.toUtf8();
                gt_bridge_add_gtzip_source(utf8.constData());
                refresh_if_changed(state, true);
            }
        });
        QAction *refreshAct = menu.addAction("Refresh List");
        QObject::connect(refreshAct, &QAction::triggered, [state]() {
            refresh_if_changed(state, true);
        });
        QAction *allOutAct = menu.addAction("All OUT");
        QObject::connect(allOutAct, &QAction::triggered, [state]() {
            for (const SourceItem &item : state->items) {
                if (item.active) {
                    gt_bridge_play_out(item.id);
                }
            }
        });
        menu.exec(fileBtn->mapToGlobal(QPoint(0, fileBtn->height())));
    });
    topBar->addWidget(fileBtn);

    auto *ctrlTabBtn = new QPushButton("Ctrl", root);
    ctrlTabBtn->setToolTip("Controller");
    ctrlTabBtn->setCheckable(true);
    ctrlTabBtn->setChecked(true);
    ctrlTabBtn->setStyleSheet(tabStyle);
    topBar->addWidget(ctrlTabBtn);

    auto *dsTabBtn = new QPushButton("Data", root);
    dsTabBtn->setToolTip("Data Sources");
    dsTabBtn->setCheckable(true);
    dsTabBtn->setStyleSheet(tabStyle);
    topBar->addWidget(dsTabBtn);

    topBar->addStretch();
    mainLayout->addLayout(topBar);

    auto *stack = new QStackedWidget(root);
    stack->setMinimumWidth(0);
    mainLayout->addWidget(stack, 1);

    // Page 0: Controller
    auto *controllerPage = new QWidget(stack);
    auto *ctrlLayout = new QVBoxLayout(controllerPage);
    ctrlLayout->setContentsMargins(0, 0, 0, 0);
    ctrlLayout->setSpacing(5);

    auto *headerBar = new QHBoxLayout();
    headerBar->setSpacing(4);

    state->countLabel = new QLabel("GT Items (0)", controllerPage);
    state->countLabel->setStyleSheet("color: #f8fafc; font-weight: 700; font-size: 11px;");
    headerBar->addWidget(state->countLabel);

    state->searchEdit = new QLineEdit(controllerPage);
    state->searchEdit->setPlaceholderText("Search...");
    state->searchEdit->setMinimumWidth(40);
    state->searchEdit->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Fixed);
    state->searchEdit->setStyleSheet(
        "QLineEdit { background: #141c28; color: #f8fafc; border: 1px solid #2a394e; "
        "border-radius: 4px; padding: 3px 6px; font-size: 11px; }"
        "QLineEdit:focus { border-color: #3b82f6; }"
    );
    QObject::connect(state->searchEdit, &QLineEdit::textChanged, [state]() {
        rebuild_cards(state);
    });
    headerBar->addWidget(state->searchEdit, 1);

    QString iconBtnStyle =
        "QPushButton { background: #182231; color: #cbd5e1; border: 1px solid #2a394e; "
        "border-radius: 4px; padding: 0px; font-size: 11px; }"
        "QPushButton:hover { background: #223044; color: #ffffff; }"
        "QPushButton:checked { background: #1e3a5f; border-color: #3b82f6; color: #ffffff; }";

    state->gridBtn = new QPushButton("\xE2\x8A\x9E", controllerPage);
    state->gridBtn->setCheckable(true);
    state->gridBtn->setChecked(true);
    state->gridBtn->setFixedSize(22, 22);
    state->gridBtn->setToolTip("Grid View");
    state->gridBtn->setStyleSheet(iconBtnStyle);

    state->listBtn = new QPushButton("\xE2\x98\xB0", controllerPage);
    state->listBtn->setCheckable(true);
    state->listBtn->setFixedSize(22, 22);
    state->listBtn->setToolTip("List View");
    state->listBtn->setStyleSheet(iconBtnStyle);

    QObject::connect(state->gridBtn, &QPushButton::clicked, [state]() {
        state->gridMode = true;
        state->gridBtn->setChecked(true);
        state->listBtn->setChecked(false);
        rebuild_cards(state);
    });
    QObject::connect(state->listBtn, &QPushButton::clicked, [state]() {
        state->gridMode = false;
        state->listBtn->setChecked(true);
        state->gridBtn->setChecked(false);
        rebuild_cards(state);
    });
    headerBar->addWidget(state->gridBtn);
    headerBar->addWidget(state->listBtn);

    ctrlLayout->addLayout(headerBar);

    auto *scroll = new QScrollArea(controllerPage);
    scroll->setWidgetResizable(true);
    scroll->setMinimumWidth(0);
    scroll->setFrameShape(QFrame::NoFrame);
    state->cardsContainer = new QWidget(scroll);
    state->cardsContainer->setStyleSheet("background: transparent;");
    state->cardsLayout = new QGridLayout(state->cardsContainer);
    state->cardsLayout->setContentsMargins(0, 0, 0, 0);
    state->cardsLayout->setSpacing(5);
    scroll->setWidget(state->cardsContainer);
    ctrlLayout->addWidget(scroll, 1);

    stack->addWidget(controllerPage);

    // Page 1: Data Sources (Milestone 3)
    auto *dsPage = new QWidget(stack);
    auto *dsLayout = new QVBoxLayout(dsPage);
    auto *dsNote = new QLabel(
        "Data Sources (CSV, JSON & Google Sheets)\n\n"
        "Coming in Milestone 3: bind spreadsheet columns directly to GT Title TextBlocks\n"
        "with live Prev/Next row controls and automatic polling.",
        dsPage);
    dsNote->setWordWrap(true);
    dsNote->setAlignment(Qt::AlignCenter);
    dsNote->setStyleSheet("color: #94a3b8; font-size: 11px; padding: 12px;");
    dsLayout->addWidget(dsNote);
    stack->addWidget(dsPage);

    QObject::connect(ctrlTabBtn, &QPushButton::clicked, [stack, ctrlTabBtn, dsTabBtn]() {
        stack->setCurrentIndex(0);
        ctrlTabBtn->setChecked(true);
        dsTabBtn->setChecked(false);
    });
    QObject::connect(dsTabBtn, &QPushButton::clicked, [stack, ctrlTabBtn, dsTabBtn]() {
        stack->setCurrentIndex(1);
        dsTabBtn->setChecked(true);
        ctrlTabBtn->setChecked(false);
    });

    refresh_if_changed(state, true);

    auto *timer = new QTimer(root);
    timer->setInterval(400);
    QObject::connect(timer, &QTimer::timeout, [state]() {
        refresh_if_changed(state, false);
    });
    timer->start();

    return static_cast<void *>(root);
}
