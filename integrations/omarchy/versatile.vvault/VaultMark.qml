import QtQuick
import QtQuick.Shapes

Item {
  id: root
  required property color ink

  Shape {
    anchors.centerIn: parent
    width: 24
    height: 24
    scale: Math.min(root.width, root.height) / 24

    ShapePath {
      strokeColor: root.ink
      strokeWidth: 1.8
      fillColor: "transparent"
      PathSvg { path: "M20 12 A8 8 0 1 1 4 12 A8 8 0 1 1 20 12 Z M4 12 H20 M8 5.1 L16 18.9 M16 5.1 L8 18.9" }
    }

    ShapePath {
      strokeColor: "transparent"
      fillColor: root.ink
      PathSvg { path: "M14.3 12 A2.3 2.3 0 1 1 9.7 12 A2.3 2.3 0 1 1 14.3 12 Z" }
    }
  }
}
