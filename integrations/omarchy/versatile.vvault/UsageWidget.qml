import QtQuick
import QtQuick.Controls as Controls
import Quickshell.Io
import qs.Commons as Commons
import qs.Ui as Ui

Ui.Panel {
  id: root
  moduleName: "versatile.vvault"

  readonly property color ink: bar ? bar.foreground : Commons.Color.foreground
  readonly property color muted: Qt.rgba(ink.r, ink.g, ink.b, 0.72)
  readonly property string typeface: bar ? bar.fontFamily : Commons.Style.font.family
  readonly property var harnessNames: ({ claude: "Claude Code", codex: "Codex", grok: "Grok", antigravity: "Antigravity" })
  readonly property int cardWidth: Commons.Style.space(282)
  readonly property int cardGap: Commons.Style.space(12)
  readonly property int rowsPerPage: accounts.length >= 4 ? 2 : 1
  readonly property int columns: {
    const width = popup.availableCardWidth - popup.padding * 2
    const fit = Math.floor((width + cardGap) / (cardWidth + cardGap))
    const maxColumns = rowsPerPage === 2 ? 2 : 3
    return Math.max(1, Math.min(maxColumns, fit, accounts.length))
  }
  readonly property int pageSize: columns * rowsPerPage
  readonly property int pageCount: Math.ceil(accounts.length / pageSize)
  readonly property int pageIndex: Math.max(0, Math.min(page, pageCount - 1))

  property var accounts: []
  property int page: 0
  property string error: ""
  property double nowMs: Date.now()

  implicitWidth: barButton.implicitWidth
  implicitHeight: barButton.implicitHeight

  function readUsage(refresh) {
    if (usage.running) return
    error = ""
    const binary = String(setting("binary", "vvault")).trim() || "vvault"
    usage.command = ["/usr/bin/env", "--", binary, "usage"].concat(refresh ? ["--refresh"] : [])
    usage.running = true
  }

  function turnPage(offset) {
    if (pageCount > 1) page = (pageIndex + offset + pageCount) % pageCount
  }

  function accountMeta(account) {
    return [harnessNames[account.harness] || account.harness,
      account.status && account.status.plan, account.default && "Default"].filter(Boolean).join(" · ")
  }

  function resetLabel(timestamp) {
    if (!timestamp) return ""
    const minutes = Math.ceil((timestamp * 1000 - nowMs) / 60000)
    if (minutes <= 0) return "Reset due"
    if (minutes >= 1440) return "Resets in " + Math.floor(minutes / 1440) + "d " + Math.floor(minutes % 1440 / 60) + "h"
    if (minutes >= 60) return "Resets in " + Math.floor(minutes / 60) + "h " + minutes % 60 + "m"
    return "Resets in " + minutes + "m"
  }

  function usageNote(account) {
    if (!account.login) return "API key accounts do not have subscription quotas."
    if (account.status && !account.status.logged_in) return "Sign in to this account again in Versatile Vault."
    return "No subscription limits reported for this account."
  }

  onOpenedChanged: if (opened) {
    nowMs = Date.now()
    readUsage(false)
  }
  onPageIndexChanged: viewport.contentY = 0

  Process {
    id: usage
    stdout: StdioCollector { id: output; waitForEnd: true }

    onExited: function(code) {
      if (code !== 0) {
        root.error = code === 126 || code === 127
          ? "Vault CLI not found. Install vvault or set its path in the widget settings."
          : "Could not read Vault usage. Check that vvault usage works in a terminal."
        return
      }
      try {
        const snapshot = JSON.parse(output.text)
        if (!Array.isArray(snapshot.accounts)) throw new Error("Missing accounts")
        root.accounts = snapshot.accounts
        root.page = root.pageIndex
        root.nowMs = Date.now()
      } catch (error) {
        root.error = "Vault returned invalid usage data."
      }
    }
  }

  Timer {
    interval: 30000
    running: root.opened
    repeat: true
    onTriggered: root.nowMs = Date.now()
  }

  Ui.BarIconButton {
    id: barButton
    anchors.fill: parent
    bar: root.bar
    tooltipText: "Versatile Vault"
    iconComponent: Component { VaultMark { ink: barButton.foreground } }
    onPressed: function(button) {
      if (button === Qt.LeftButton) root.toggle()
    }
  }

  Ui.KeyboardPanel {
    id: popup
    anchorItem: barButton
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: keys
    contentWidth: popup.fittedContentWidth(root.columns * root.cardWidth
      + (root.columns - 1) * root.cardGap + 2 * popup.padding)
    contentHeight: popup.fittedContentHeight(content.implicitHeight, Commons.Style.space(root.rowsPerPage === 2 ? 640 : 480))

    Ui.PanelKeyCatcher {
      id: keys
      anchors.fill: parent
      onCloseRequested: root.close()
      onTabRequested: direction => root.switchPanel(direction)
      onMoveRequested: function(dx, dy) {
        if (dx) root.turnPage(dx)
        if (dy) viewport.contentY = Math.max(0, Math.min(viewport.contentHeight - viewport.height,
          viewport.contentY + dy * Commons.Style.space(48)))
      }
      onTextKey: function(key) { if (key.toLowerCase() === "r") root.readUsage(true) }

      Flickable {
        id: viewport
        anchors.fill: parent
        clip: true
        contentHeight: content.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.VerticalFlick
        interactive: contentHeight > height
        Controls.ScrollBar.vertical: Controls.ScrollBar { policy: Controls.ScrollBar.AsNeeded }

        Column {
          id: content
          width: viewport.width
          spacing: Commons.Style.space(12)

          Ui.PanelHero {
            iconComponent: Component {
              VaultMark {
                width: Commons.Style.font.display
                height: width
                ink: root.ink
              }
            }
            title: "Versatile Vault"
            meta: "Subscription usage"
            fontFamily: root.typeface
            foreground: root.ink
            trailingControl: Component {
              Ui.Button {
                text: usage.running ? "Reading…" : "Refresh"
                enabled: !usage.running
                fontFamily: root.typeface
                foreground: root.ink
                bordered: true
                onClicked: root.readUsage(true)
              }
            }
          }

          Ui.PanelSeparator { foreground: root.ink }

          Caption {
            width: parent.width
            visible: root.error !== "" || root.accounts.length === 0
            text: root.error || (usage.running ? "Reading usage…" : "No Vault accounts yet. Add an account in Versatile Vault.")
            wrapMode: Text.WordWrap
          }

          Grid {
            id: cards
            width: parent.width
            columns: root.columns
            spacing: root.cardGap
            visible: root.accounts.length > 0

            Repeater {
              model: root.accounts.slice(root.pageIndex * root.pageSize, (root.pageIndex + 1) * root.pageSize)
              AccountCard {
                required property var modelData
                account: modelData
                width: Math.max(1, (cards.width - (root.columns - 1) * cards.spacing) / root.columns)
              }
            }
          }

          Row {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: root.pageCount > 1
            spacing: Commons.Style.space(8)

            Ui.Button { text: "‹"; tooltipText: "Previous accounts"; onClicked: root.turnPage(-1) }
            Caption {
              anchors.verticalCenter: parent.verticalCenter
              text: (root.pageIndex + 1) + " / " + root.pageCount
            }
            Ui.Button { text: "›"; tooltipText: "Next accounts"; onClicked: root.turnPage(1) }
          }
        }
      }
    }
  }

  component AccountCard: Rectangle {
    id: card
    required property var account
    readonly property var limits: account.limits
    readonly property var quotas: limits ? (limits.groups || [limits]).filter(group => group.session || group.weekly) : []
    readonly property int inset: Commons.Style.space(12)
    implicitHeight: cardBody.implicitHeight + 2 * inset
    radius: Commons.Style.cornerRadius
    color: Qt.rgba(root.ink.r, root.ink.g, root.ink.b, 0.06)

    Column {
      id: cardBody
      x: card.inset
      y: card.inset
      width: Math.max(1, card.width - 2 * card.inset)
      spacing: Commons.Style.space(9)

      Column {
        width: parent.width
        spacing: Commons.Style.space(2)

        Caption {
          width: parent.width
          text: card.account.label
          color: root.ink
          font.pixelSize: Commons.Style.font.title
          font.bold: true
          elide: Text.ElideRight
        }
        Caption {
          width: parent.width
          text: root.accountMeta(card.account)
          elide: Text.ElideRight
        }
      }

      Repeater {
        model: card.quotas

        Column {
          required property var modelData
          width: cardBody.width
          spacing: Commons.Style.space(8)
          Caption {
            width: parent.width
            visible: text !== ""
            text: modelData.name || ""
            font.bold: true
            wrapMode: Text.Wrap
          }
          Meter { name: "5-hour window"; quota: modelData.session }
          Meter { name: "7-day window"; quota: modelData.weekly }
        }
      }

      Caption {
        width: parent.width
        visible: card.quotas.length === 0
        text: root.usageNote(card.account)
        wrapMode: Text.WordWrap
      }
      Caption {
        visible: text !== ""
        text: card.quotas.length > 0 && card.limits.captured_at
          ? "Last observed " + Qt.formatDateTime(new Date(card.limits.captured_at * 1000), "MMM d, HH:mm")
          : ""
      }
    }
  }

  component Caption: Text {
    textFormat: Text.PlainText
    color: root.muted
    font.family: root.typeface
    font.pixelSize: Commons.Style.font.body
  }

  component Meter: Column {
    id: meter
    required property string name
    required property var quota
    readonly property real used: quota ? Math.max(0, Math.min(quota.percent, 100)) : 0

    width: parent.width
    visible: !!quota
    spacing: Commons.Style.space(4)

    Item {
      width: parent.width
      height: label.implicitHeight
      Caption { id: label; text: meter.name; color: root.ink }
      Caption {
        anchors.right: parent.right
        text: Math.round(meter.used) + "% used"
        color: root.ink
        font.bold: true
      }
    }

    Rectangle {
      width: parent.width
      height: Commons.Style.space(5)
      radius: height / 2
      color: Qt.rgba(root.ink.r, root.ink.g, root.ink.b, 0.16)
      Rectangle {
        width: parent.width * meter.used / 100
        height: parent.height
        radius: parent.radius
        color: meter.used >= 90 ? Commons.Color.urgent : Commons.Color.accent
      }
    }
    Caption {
      visible: text !== ""
      text: meter.quota ? root.resetLabel(meter.quota.resets_at) : ""
    }
  }
}
