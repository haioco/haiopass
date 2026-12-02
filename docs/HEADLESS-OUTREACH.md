# Headless 3.1.0 — ticket informs (DRAFT — do not send until approved)

Two customers asked specifically about running HaioGate on a Linux server.
Now that v3.1.0 ships `haiobypass-headless`, inform them. Draft below.

Channel: Bale Safir (Agent API `POST /api/v1/messages/send/`), email fallback
only on Bale code 17. Phone format `98` + mobile[1:].

Dry-run findings (2026-12-02, no messages sent):
- The original literal command line `curl -x http://127.0.0.1:11032 https://gemini.google.com`
  in draft 1 triggered a WAF challenge (HTTP 400 `x-haio-waf: challenge`). It has
  been replaced above with a plain Persian sentence; all sanitized variants pass.
- The Agent API currently reports `skipped.not_activated:1` for both mobiles —
  both must be added with `staff_campaign_activate` to their campaign's
  activation allowlist before the send path will enqueue them. Alternatively
  send via raw Bale Safir (skill §A.2), which has no activation gate.
- No send has been made; explicit user approval is still required.

---

## 1. Primary — ticket a6ad6300-faf0-4560-a9e5-6043a59d2119

- Name: omid moghadasi — mobile 09136424205 — Bale 989136424205
- email: omoghadasi@gmail.com — HaioGate 50GB, active to 2026-12-31
- Context: explicitly wanted to run the anti-sanction service on a Linux **server**.
  Earlier staff reply said a server version was not possible and sent him the
  old `haiogateway.sh` script. He replied: «ن من برای سرور میخوام».

**Bale / text:**

```
سلام {name} عزیز 🌟
پیام قبلیتون درباره اجرای تحریم‌شکن روی سرور لینوکس رو بررسی کردیم. خوشحالیم بگیم نسخهٔ سروری رسماً عرضه شد 👋

در نسخه ۳.۱.۰، باینری haiobypass-headless اضافه کرده‌ایم: بدون رابط گرافیکی، مخصوص سرورهای لینوکس. همان لینک دسترسی تک کاربرهٔ شماست و فقط دامنه‌های تحریم‌شده از تونل عبور میکنند، بقیه مستقیم میروند.

شروع سریع:
۱) دانلود باینری از لینک زیر
۲) haiobypass-headless set-key  (لینک دسترسی خودتون رو وارد کنید)
۳) haiobypass-headless start
۴) یک درخواست آزمایشی با پروکسی محلی (پورت ۱۱۰۳۲) بزنید.

📦 لینک دانلود و فایل:
https://github.com/haioco/haiopass/releases/tag/v3.1.0
📖 راهنمای کامل سرور (systemd، تنظیمات، اتصال LAN):
https://github.com/haioco/haiopass/blob/main/docs/HEADLESS.md

اگر سوالی در راه اندازی پیش آمد، تیم پشتیبانی هر روز ۸ تا ۲۴ کنار شماست:
📞 021-56138461
🙏 خوشحال میشیم نتیجه رو با ما در میون بذارید.
```

Email subject (fallback only): `نسخه سروری تحریم‌شکن هایو منتشر شد`

---

## 2. Secondary — ticket 1dae26c8-0727-4982-b007-722450eb041b

- Name: سام ظهیری — mobile 09176054323 — Bale 989176054323
- email: only legacy placeholder `mobile_09176054323@legacy.haiocloud.com` → Bale preferred
- Context: asked for Linux setup guide + adding domains (domains were added then).
  Staff pointed to the GUI app only.

**Bale / text:**

```
سلام {name} عزیز 🌟
پیامتون درباره راه اندازی تحریم‌شکن روی لینوکس و اضافه کردن دامنه‌ها رو دیدیم. دامنه‌های درخواستی قبلاً اضافه شدن ✅ و حالا نسخهٔ مخصوص سرور لینوکس هم عرضه شده.

در نسخه ۳.۱.۰ باینری haiobypass-headless رو اضافه کرده‌ایم: بدون رابط گرافیکی، مناسب سرورها و دستگاه‌هایی که فقط خط فرمان دارند. روی لینوکس معمولی هم میشود از اپلیکیشن دسکتاپ ۳.۱.۰ استفاده کنید.

📦 دانلود:
https://github.com/haioco/haiopass/releases/tag/v3.1.0
📖 راهنمای سرور (set-key / start / systemd):
https://github.com/haioco/haiopass/blob/main/docs/HEADLESS.md

📞 پشتیبانی هر روز ۸ تا ۲۴: 021-56138461
🙏 خوشحال میشیم نظرتون رو درباره نسخهٔ جدید بشنویم.
```

Email subject (fallback only): `نسخه لینوکس سروری تحریم‌شکن هایو منتشر شد`

---

## Deliberately skipped

- fef0eb4c — home modem question, no router/headless build; do not claim router support.
- a612a5a2 — per-app DNS routing / country-exit request, unrelated to headless.
