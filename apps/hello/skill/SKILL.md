---
name: hello
description: Launch and inspect the Hello EwokOS macOS HIG component showcase (os.app.Hello / os.widget.HelloShowcase).
---

# Hello EwokOS (`@ewok/hello`)

## Entities
- **`os.widget.HelloShowcase`** (`widgets/showcase/HelloShowcaseWidget.tsx`): Interactive showcase widget featuring tabs (`general`, `controls`, `activity`), buttons, text inputs, live theme tokens, and ScrollView activity logs.
- **`os.app.Hello`** (`app/App.tsx`): Windowed application shell hosting `<HelloShowcaseWidget />`.

## Usage
- Launch `/apps/hello` to verify responsive NSH layout, typography, hit-testing, and live theme switching.
