Output demo/hero.gif

Require xmres

Set Shell "bash"
Set FontFamily "MesloLGM Nerd Font Mono"
Set FontSize 14
Set Width 1200
Set Height 700
Set Padding 14
Set Margin 10
Set MarginFill "#0f111a"
Set BorderRadius 10
Set WindowBar Colorful
Set Theme "TokyoNight"
Set TypingSpeed 65ms
Set Framerate 12

Hide
Type "XDG_CONFIG_HOME=/tmp/xmres-demo-cfg XDG_DATA_HOME=/tmp/xmres-demo-data xmres open ./examples/ecommerce-orders"
Enter
Sleep 1.8s
Show

# Focus Collections, load "Login (JWT + Session Cookie)", and send it
Type "1"
Sleep 400ms
Type "j"
Sleep 450ms
Enter
Sleep 500ms
Type "r"
Sleep 1.6s

# Focus Response and open Tests tab to show PASS assertions
Type "3"
Sleep 400ms
Shift+Tab
Sleep 300ms
Shift+Tab
Sleep 1.8s

# Back to Body tab
Tab
Sleep 250ms
Tab
Sleep 700ms

# Filter Collections for "List" and load "List Products (Paginated)"
Type "1"
Sleep 350ms
Type "/"
Sleep 300ms
Type "List"
Sleep 450ms
Enter
Sleep 400ms
Type "j"
Sleep 350ms
Enter
Sleep 500ms
Type "r"
Sleep 1.8s

# Clear filter? Just open Command Palette -> OpenAPI Explorer
Ctrl+P
Sleep 500ms
Type "OpenAPI"
Sleep 500ms
Enter
Sleep 1.8s
Escape
Sleep 400ms

# Open Execution History viewer
Type "H"
Sleep 1.6s
Escape
Sleep 400ms

# Clean exit
Hide
Type "q"
Sleep 400ms
