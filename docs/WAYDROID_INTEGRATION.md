# Waydroid integration on x86_64 Linux

This guide is for an AMD- or Intel-based x86_64 Linux PC. Waydroid runs an
Android system image in a Linux container; it is not an Android emulator or an
ARM-to-x86 translator. Digitalis is an Android native bridge that must be
integrated into a compatible x86_64 Android system image. Installing a `.so`
on the Linux host, or copying it into a running Waydroid session, does not
enable ARM64 Android applications.

> **Current project scope:** `rom-analyzer` scans ROM/APK contents, and
> `oem-runner` generates a starter bundle of OverlayFS scripts, a property
> file, and init declarations. The bundle is not an installable Android image,
> a Binder HAL implementation, or a Digitalis build. Review and integrate its
> output into a compatible Android image build; a scan report alone is not an
> overlay.

## 1. Check the host

Confirm the PC is x86_64 and the Linux distribution supports Waydroid:

```sh
uname -m
```

The expected output is `x86_64`. Use a Wayland desktop session and a kernel
with the binder support required by your distribution's Waydroid package. Refer
to the [Waydroid installation guide](https://docs.waydro.id/usage/install-on-desktops)
and your distribution's kernel documentation for current prerequisites.

## 2. Install Waydroid

Follow the official instructions for your distribution. For example, on
Debian/Ubuntu releases where Waydroid is not in the distribution repository,
the current documented setup is:

```sh
sudo apt install curl ca-certificates
curl -s https://repo.waydro.id | sudo bash
sudo apt update
sudo apt install waydroid
```

On Fedora, install with `sudo dnf install waydroid`. Use your distribution's
official package and repository instructions rather than mixing package
sources.

Initialize Waydroid with its standard images:

```sh
sudo waydroid init
```

If initialization prompts for OTA URLs in its UI, use
`https://ota.waydro.id/system` for System and
`https://ota.waydro.id/vendor` for Vendor.

Start the container and session, then launch the UI:

```sh
sudo waydroid container start
waydroid session start
waydroid show-full-ui
```

The session command runs as your desktop user, not with `sudo`.

## 3. Obtain and verify Digitalis for the Android image

Use the Digitalis branch/release that matches the Android version and product
you intend to build. Follow the
[Digitalis project instructions](https://github.com/DigitalisX64/digitalis)
for building and verifying its binary-only prebuilts. Its documented bundle
currently identifies the translator as
`system/lib64/libberberis_arm64.so` and supplies
`digitalis-prebuilts.mk`; do not assume the library is named
`libdigitalis.so`. Check the actual bundle and its manifest:

```sh
find digitalis/dist/digitalis-prebuilts -type f -name '*.so' -print
grep -R "native.bridge" digitalis/dist/digitalis-prebuilts
```

Digitalis must match the Android release and product image. Follow its
generated makefile and integration instructions to include the translator,
proxy libraries, guest libraries, configuration, init files, and native-bridge
properties in a custom x86_64 Android system image. The project README's
generated makefile and integration steps are for an Android image build, not
commands for installing Digitalis into Waydroid's live container. Check that
the translator exports `NativeBridgeItf` and that all included binaries match
their expected architectures before building or distributing an image.

The host `proxy-bridge` crate in this workspace is a small C-ABI callback
library; it is not the Digitalis translator or an implementation of Android's
`NativeBridgeItf`.

The workspace pins the Digitalis Android 16 integration repository at
`external/digitalis`. That repository is an entry point to its AOSP manifest
and build instructions, not a standalone translator library that Cargo can
link. The `translation-core` crate provides an ELF-digest-keyed code cache and
x86_64 copy/CRC-32C primitives; it does not yet expose the Android
`NativeBridgeCallbacks` table or replace the Digitalis/Berberis translator.
Use Digitalis's generated prebuilts and makefile to configure the actual
Android image, and set the native-bridge property to the library name in that
bundle rather than assuming a name.

## 4. Prepare and review an overlay bundle

For an extracted ROM dump and a Waydroid rootfs, `oem-runner` can generate
starter files for selected UI-related paths:

```sh
cargo run -p oem-runner -- prepare \
  --rom-dir /path/to/rom-dump \
  --waydroid-dir /path/to/waydroid-rootfs \
  --out-dir /tmp/oem-bundle \
  --analysis /path/to/bridge-plan.json \
  --dry-run
```

Remove `--dry-run` to write the scripts, synthesized `oem-bridge.prop`, and
`oem_bridge_init.rc`. The generated scripts require a compatible OverlayFS
environment and appropriate privileges; inspect them before use and do not run
them against a live container or host root without understanding the impact.
The init file references `/system/bin/oem-hal-mock`, which this workspace does
not yet build. The `hal-mocks` crate is process-local and does not provide an
Android Binder service. The generated files therefore need additional
Android-side implementation and integration before they can boot or satisfy
OEM clients.

Waydroid accepts custom System and Vendor images. After integrating and
validating the needed files in a matching image build, its documented
custom-image path is to put compatible image files under
`/etc/waydroid-extra/images/` and force initialization:

```sh
sudo install -d /etc/waydroid-extra/images
sudo install -m 0644 /path/to/custom/system.img /etc/waydroid-extra/images/system.img
sudo install -m 0644 /path/to/custom/vendor.img /etc/waydroid-extra/images/vendor.img
sudo waydroid init -f
```

The custom images must be a matched pair built for the Waydroid image's Android
version, architecture, partition layout, and required host integration. Follow
the [Waydroid custom-image instructions](https://github.com/waydroid/docs/blob/master/faq/using-custom-waydroid-images.md)
for the installed Waydroid version; older versions may also use
`/usr/share/waydroid-extra/images/`.

Inspect any generated or external bundle and its manifest first. Integrate
files into the corresponding System/Vendor trees of the matching Android image
source, build and validate the images, and install those images using the
steps above. Do not extract an unverified bundle over `/var/lib/waydroid`,
replace live image files, or assume the generated starter bundle is a universal
overlay format.

## 5. Verify and troubleshoot

Start Waydroid and inspect Android logs:

```sh
sudo waydroid container start
waydroid session start
waydroid log
```

Verify the guest Android version, system ABI, native-bridge property, and
service availability before testing an ARM64-only application. A translator
library being present is not sufficient if its dependencies, startup
configuration, guest libraries, or image version do not match. For Android
linker and HAL symptom triage, see
[OEM Porting Cheatsheet](./OEM_PORTING_CHEATSHEET.md).

## البدء السريع بالعربية

1. تأكد أن معمارية الجهاز `x86_64` وأن جلسة سطح المكتب تستخدم Wayland.
2. ثبّت Waydroid حسب تعليمات توزيعة Linux الرسمية، ثم نفّذ:

   ```sh
   sudo waydroid init
   sudo waydroid container start
   waydroid session start
   waydroid show-full-ui
   ```

   عند طلب روابط OTA، استخدم `https://ota.waydro.id/system` للنظام و
   `https://ota.waydro.id/vendor` لقسم Vendor.
3. لا تنسخ مكتبة Digitalis إلى Linux المضيف أو إلى حاوية Waydroid قيد التشغيل.
   يجب دمج Digitalis المتوافق مع إصدار Android داخل صورة نظام x86_64 مخصّصة.
   تحقّق من ملفات الحزمة الفعلية وملف manifest لتحديد اسم المكتبة التي يجب أن
   تشير إليها خاصية native bridge.
4. ضع `system.img` و`vendor.img` المتوافقين في
   `/etc/waydroid-extra/images/` ثم أعد التهيئة:

   ```sh
   sudo waydroid init -f
   ```

5. يمكن استخدام `oem-runner` لإنشاء ملفات overlay أولية من ROM مستخرج، لكنها
   ليست صورة قابلة للتثبيت ولا تنفذ خدمات Binder؛ يلزم دمجها ومراجعتها ضمن
   بناء صورة Android متوافقة. تقرير `rom-analyzer` وحده لتحليل الاعتماديات.
