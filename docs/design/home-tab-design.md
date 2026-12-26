# دیزاین تب اول (خانه / Home) — استخراج دقیق برای بازطراحی

> این فایل در تاریخ 2026-12-25 از سورس فعلی برنامه استخراج شده است تا مبنای بازطراحی
> باشد. مقادیر زیر **متناظر با کد فعلی** هستند (نه تخمین از روی عکس).
>
> منابع سورس:
> - مارکاپ: `src/index.html` — بخش HOME خطوط 147–273، تب‌بار خطوط 694–720
> - استایل: `src/styles/style.css` — توکن‌ها و کامپوننت‌های خانه
> - متن‌ها/منطق: `src/scripts/i18n.js`، `src/scripts/main.js`، `src/scripts/portal.js`
> - پنجره: `src-tauri/tauri.conf.json` (`width:440, height:700, minWidth:360, minHeight:540`)
>
> تم پیش‌فرض فعلی **تیره (Artemis)** است؛ حالت روشن هم در جدول توکن‌ها آمده.
> فونت: **Vazirmatn Variable** (باندل لوکال، وزن متغیر 100–900) + فونت mono برای سرور.

---

## 1) نمای کلی و ابعاد

```
┌──────────────────────────────────────────────┐ 440px (پنجره پیش‌فرض)
│ HEADER  (ارتفاع متغیر، padding: 12px 16px)    │  ← بخشی از تب نیست؛ کانتکست پوسته
│  [logo 38px] HaioBypass / v3.4.0-7   [ip] [EN] [👤] [ON]
├──────────────────────────────────────────────┤
│ .content  padding:16px  (≤380px: ‏12px)      │
│ ┌──────────────────────────────────────────┐ │ ← .view-panel: max-width 560، gap ‏14px
│ │ HERO (کارت اصلی پروکسی)                    │ │   radius 20 ، padding 16
│ │  [orb 58] عنوان اتصال          [switch]   │
│ │           متن وضعیت + dot                 │
│ │           badge کانفیگ / تعداد دامنه      │
│ │  [پروکسی|تونل TUN]  راهنمای حالت           │
│ │  ▲ آپلود   ▼ دانلود          مجموع         │ ← فقط وقتی فعال است
│ │  ──────────────────────────────────       │
│ │  2,092 دامنه | 19 مستقیم | سرور (mono)    │
│ │  مشاهده لیست دامنه‌ها · آخرین به‌روزرسانی │ ← داینامیک
│ │                         [کپی لینک][بروزرسانی]│
│ └──────────────────────────────────────────┘
│ ┌──────────────────────────────────────────┐ │ ← کارت هایو گیت (فقط کانفیگ حسابی)
│ │ هایو گیت                       [وضعیت●]   │
│ │ نام پکیج                                  │
│ │ ██████████░░░░░░░░  نوار مصرف              │
│ │ مصرف / انقضا                              │
│ │                        [مدیریت اکانت][تمدید]│
│ └──────────────────────────────────────────┘
│ دسترسی سریع                                  │ ← .section-title
│ ┌──────────────┐ ┌──────────────┐            │
│ │ [→] عبور مستقیم│ │ [⚙] تنظیمات  │            │ ← گرید ۲ ستونه
│ └──────────────┘ └──────────────┘            │
│ ┌──────────────┐                             │ ← کارت سوم (ورود آیفون) ردیف دوم، ستون اول
│ │ [QR] ورود آیفون│                            │
│ └──────────────┘                             │
│ ┌──────────────────────────────────────────┐ │ ← بنر خرید
│ │ 🛒 خرید پکیج جدید              ←         │ │
│ └──────────────────────────────────────────┘
├──────────────────────────────────────────────┤
│ TABBAR (پایین): خانه | هایو گیت | عبور | تنظیمات│ ← آیکون 19px + لیبل 14.2px
└──────────────────────────────────────────────┘
```

- پوسته (`.app-shell`): ستونی، ارتفاع `100vh`، پس‌زمینه = هالهٔ شعاعی
  `radial-gradient(circle at 0% 0%, var(--bg-glow), transparent 42%)` روی `--bg`.
- محتوای هر تب (`.view-panel`): ستونی، `gap: 14px`، حداکثر عرض `560px`، وسط‌چین،
  انیمیشن ورود `fadeUp 0.22s` (از `opacity:0; translateY(5px)`).
- اسکرول فقط روی `.content` (`overflow-y:auto`) است؛ **اسکرول‌بار مخفی** است
  (`scrollbar-width:none` + `display:none` برای `::-webkit-scrollbar`) ولی اسکرول
  با موس/تاچ/کیبورد کار می‌کند.
- در عرض 440، عرض داخلی محتوا = ‏440−32 = ‏**408px** (محدودیت 560 فعال نمی‌شود).

---

## 2) توکن‌های رنگ

### تم تیره (پیش‌فرض) — پالت Artemis

| توکن | مقدار | کاربرد |
|---|---|---|
| `--bg` | `#0b0d12` | پس‌زمینه پوسته و بدنه |
| `--bg-glow` | `rgba(124,140,255,.12)` | هالهٔ گوشهٔ بالای پوسته |
| `--surface` | `#12151d` | سطح کارت‌ها، پس‌زمینه تب‌بار، هدر کارت |
| `--surface-2` | `#171a23` | orb در حالت عادی، پس‌زمینه segmented، دکمهٔ ghost |
| `--surface-3` | `#1d212c` | ترک سوییچ خاموش، chip خنثی |
| `--border` | `rgba(255,255,255,.08)` | خط دور کارت‌ها و جداکننده‌ها |
| `--border-strong` | `rgba(255,255,255,.15)` | دور ترک سوییچ، hover دکمهٔ ghost |
| `--text` | `#eef1f8` | متن اصلی |
| `--text-2` | `#c0c6d4` | متن ثانویه، دکمهٔ ghost، مصرف هایو گیت |
| `--muted` | `#8b92a5` | متن کم‌رنگ، لیبل آمار، آیکون تب غیرفعال |
| `--faint` | `#646b7d` | (alias Artemis؛ در خانه استفادهٔ مستقیم ندارد) |
| `--brand` (`--accent`) | `#7c8cff` | رنگ اصلی: دکمه primary، سوییچ روشن، لینک، تب فعال |
| `--brand-2` (`--accent-hover`) | `#6b7cff` | انتهای گرادیان primary و سوییچ |
| `--brand-soft` (`--accent-soft`) | `rgba(124,140,255,.16)` | پس‌زمینه badge، chip legacy، آیکون quick |
| `--brand-ring` (`--accent-line`) | `rgba(124,140,255,.32)` | دور badge، فوکوس، hover کارت‌ها |
| `--success` (`--ok`, `--online`) | `#34d399` | وضعیت متصل، دانلود، نوار سهمیهٔ عادی |
| `--success-soft` (`--ok-bg`) | `rgba(52,211,153,.12)` | پس‌زمینه orb متصل، chip وضعیت ok |
| `--danger` | `#fb7185` | وضعیت failed، chip bad |
| `--danger-soft` | `rgba(251,113,133,.12)` | پس‌زمینه orb خطا، chip بد |
| `--warning` (`--warn`) | `#fbbf24` | وضعیت warn، سهمیه ≥85٪ |
| `--header` | `linear-gradient(135deg,#1d212c,#12151d 55%,#171a23)` | گرادیان هدر پوسته |
| `--header-glow` | `radial-gradient(... at 82% -20%, rgba(124,140,255,.32), transparent 55%)` | درخشش هدر |
| `--shadow` | `0 14px 36px -10px rgba(0,0,0,.65), 0 2px 8px rgba(0,0,0,.35)` | سایهٔ کارت hero |
| `--shadow-sm` | `0 1px 2px rgba(0,0,0,.4)` | سایهٔ کارت‌ها و دکمهٔ segmented فعال |
| `--radius` / `--radius-sm` | `14px` / `10px` | شعاع کارت عمومی / دکمه و فیلد |

### تم روشن (در تنظیمات قابل انتخاب است)

| توکن | مقدار |
|---|---|
| `--bg` / `--surface` / `--surface-2` / `--surface-3` | `#f4f6fb` / `#ffffff` / `#f1f5f9` / `#e5ebf4` |
| `--border` / `--border-strong` | `#e2e8f0` / `#cbd5e1` |
| `--text` / `--text-2` / `--muted` | `#0f172a` / `#475569` / `#7b8aa0` |
| `--brand` / `--brand-2` | `#5b5bd6` / `#8b5cf6` |
| `--brand-soft` / `--brand-ring` | `rgba(91,91,214,.10)` / `rgba(91,91,214,.25)` |
| `--success` / `--danger` / `--warning` | `#16a34a` / `#dc2626` / `#d97706` |
| `--header` | `linear-gradient(135deg,#4f46e5,#7c3aed 55%,#9333ea)` |
| `--radius` / `--radius-sm` | `16px` / `10px` |

نکته‌های دقیق رنگ:
- رنگ‌های hardcode داخل کامپوننت‌ها: ترک سوییچ و دکمهٔ primary متن/ناب سفید (`#fff`)،
  سایهٔ هدر `rgba(49,46,129,.65)` (هاردکد و در هر دو تم ثابت)،
  پس‌زمینهٔ نوار سهمیه `rgba(148,163,184,.22)`، گرادیان سهمیه سبز
  `#22c55e→#16a34a` (پایدار، مستقل از تم)، هشدار `#f59e0b→#d97706`، بد `#ef4444→#dc2626`.
- وضعیت ON در badge هدر: `background: rgba(34,197,94,.28)`، متن `#86efac`، دور `rgba(134,239,172,.45)`.

---

## 3) تایپوگرافی

فونت پایه روی `body`: ‏**Vazirmatn Variable** با استک
`'Vazirmatn Variable', 'Vazirmatn', 'Vazir', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif` —
سایز پایهٔ بدنه 13px، ارتفاع خط 1.45، ضد‌لرزش (`antialiased`, `optimizeLegibility`).
همهٔ دکمه‌ها/ورودی‌ها `font: inherit` می‌گیرند. فونت mono:
`ui-monospace, SFMono-Regular, Menlo, Consolas` (فقط مقدار سرور و اعداد خاص).

| عنصر | فونت | سایز | وزن | نکات |
|---|---|---|---|---|
| عنوان hero (`#toggleTitle`) | Vazirmatn | 16px (≤380px: ‏14.5px) | 800 | `letter-spacing:-0.2px`، ارتفاع خط 1.25 |
| متن وضعیت اتصال (`.conn-text`) | Vazirmatn | 11px | 500 | رنگ وابسته به وضعیت (بخش ۷) |
| badge کانفیگ (`.config-badge`) | Vazirmatn | 9.5px | 600 | همیشه `ltr` و `unicode-bidi:plaintext` |
| تعداد دامنه (`.hero-sub`) | Vazirmatn | 10.5px | — | رنگ `--muted`، حداقل ارتفاع 13px |
| دکمه‌های حالت (Proxy/TUN) | Vazirmatn | 11.5px | 600 (از segmented) | padding ‏`5px 12px` |
| راهنمای حالت (`.mode-hint`) | Vazirmatn | 11.5px | — | `--muted`، حداقل عرض 140px |
| ترافیک (`.traffic-row`) | Vazirmatn | 11.5px | — | اعداد `tabular-nums`، فلش 9px |
| مقدار آمار (`.stat-value`) | Vazirmatn | 16px | 800 | تک‌خط با ellipsis |
| مقدار سرور (`.stat-value.mono`) | mono | 11px | 600 | `host:port` |
| برچسب آمار (`.stat-label`) | Vazirmatn | 9.5px | 700 | `letter-spacing:.55px`، `--muted` |
| لینک دامنه (`.domain-link`) | Vazirmatn | 10.5px | 600 | `--brand` با زیرخط dashed |
| زمان آخرین به‌روزرسانی | Vazirmatn | 10px | — | `--muted` |
| دکمه‌های کوچک (`.btn.sm`) | Vazirmatn | 11px | 700 (از `.btn`) | padding ‏`6px 11px`، radius ‏9px |
| نام پکیج هایو گیت | Vazirmatn | 13px | bold (از `<strong>`) | — |
| مصرف (`#homeHgUsage`) | Vazirmatn | 11px | — | `--text-2` |
| متای سهمیه / انقضا | Vazirmatn | 10.5px | — | `--muted` |
| عنوان بخش («دسترسی سریع») | Vazirmatn | 10.5px | 800 | `--muted`، `letter-spacing:.8px` |
| عنوان کارت سریع | Vazirmatn | 11.5px | 700 | ellipsis تک‌خط |
| زیرعنوان کارت سریع | Vazirmatn | 10px | — | `--muted`، ellipsis تک‌خط |
| بنر خرید — عنوان | Vazirmatn | 12px | 800 | `--brand` |
| بنر خرید — زیرعنوان | Vazirmatn | 10px | — | `--muted` |
| لیبل تب‌بار | Vazirmatn | **14.2px** (≤380px: ‏13.6px) | 700 | ellipsis تک‌خط |
| نام برنامه (هدر) | Vazirmatn | 15px | 800 | سفید روی هدر |
| نسخه (هدر) | Vazirmatn | 10px | 600 | `rgba(255,255,255,.72)` |

---

## 4) فاصله‌ها، شعاع‌ها و سایه‌ها

| عنصر | padding | radius | border | سایه |
|---|---|---|---|---|
| کارت hero | `16px` (≤380px: ‏14px) | 20px | 1px `--border` | `--shadow` |
| کارت هایو گیت (`.card`) | `14px` | `--radius` ‏(14/16) | 1px `--brand-ring` | `--shadow-sm` |
| کارت سریع | `12px` | 14px | 1px `--border` | `--shadow-sm` |
| بنر خرید | `12px 14px` | 14px | 1px ‏color-mix ‏brand ‏22% | ندارد |
| آیکون سریع (`.quick-icon`) | — (34×34) | 10px | ندارد | ندارد |
| orb وضعیت | — (58×58 دایره) | 50% | 1px | وضعیت متصل: هالهٔ 6px |
| سوییچ بزرگ (`.switch-lg`) | — (56×32) | 999px (track) | 1px `--border-strong` | knob با سایهٔ خفیف |
| segmented حالت | `3px` (ظرف)، دکمه `5px 12px` | 10px (ظرف)، 7px (دکمه) | 1px `--border` (ظرف) | دکمهٔ فعال `--shadow-sm` |
| badgeها (pill) | `2px 8px` (کانفیگ)، `2px 7px` (chip) | 999px | 1px `--brand-ring` (کانفیگ) | ندارد |
| نوار سهمیه | ارتفاع 6px | 999px | ندارد | ندارد |
| تب‌بار | ظرف `6px 8px`، دکمه `7px 4px 5px` | دکمه 12px | بالای ظرف 1px `--border` | سایهٔ بالایی ملایم |

فاصله‌های عمودی داخل hero (از بالا به پایین):
`hero-main` (orb 58 ← عنوان/وضعیت) → `mode-row` با `margin-top:12px` →
`traffic-row` با `margin-top:8px` (مخفی مگر هنگام اتصال) →
`stats` با `margin-top:14px; padding-top:12px; border-top` →
`domain-meta` با `margin-top:10px` → `hero-actions` با `margin-top:10px` (دکمه‌ها در انتهای ردیف).

---

## 5) اجزا به ترتیب نمایش

### 5.1 پوستهٔ اطراف (خارج از تب؛ برای کانتکست بازطراحی)

- **هدر** (`.app-header`): پس‌زمینه `--header` + `--header-glow`، متن سفید،
  سایهٔ `0 6px 24px -12px rgba(49,46,129,.65)`، پدینگ `12px 16px` (+ safe-area بالا).
  سمت شروع: لوگو 38×38 (radius ‏11px، پس‌زمینه `rgba(255,255,255,.14)`، پدینگ 4px)
  + نام برنامه 15px/800 و نسخه 10px زیر آن.
  سمت پایان: دکمهٔ تم (30×30، آیکون ماه/خورشید وابسته به تم)، دکمهٔ زبان
  (`EN`/`فا`، حداقل عرض 34px)، چیپ حساب، و badge وضعیت ON/OFF.
- **نوار به‌روزرسانی** (`.update-banner`): بین هدر و محتوا، فقط هنگام وجود آپدیت
  (با انیمیشن `slideDown`). جزئی از تب خانه نیست.
- **تب‌بار پایین** (`.tabbar`): پس‌زمینه `--surface`، خط بالایی 1px، سایهٔ بالایی
  `0 -8px 24px -18px rgba(15,23,42,.35)`، پدینگ پایین + `safe-area-inset-bottom`.
  چهار تب `flex:1` ستونی (آیکون 19px + لیبل، gap ‏2px). تب فعال: متن و آیکون
  `--brand` روی `--brand-soft` با radius ‏12px؛ غیرفعال: `--muted`.

### 5.2 کارت Hero — وضعیت پروکسی (`#heroCard`)

پس‌زمینه: هالهٔ شعاعی از گوشهٔ بالا-آغازین
(`radial-gradient(circle at 92% 0%, var(--brand-soft), transparent 46%)`) روی `--surface`.

ردیف اول (`.hero-main`، فلکس با gap ‏12px):
1. **orb** (`#statusOrb`، ‏58×58 دایره): آیکون سپر-تیک (SVG، خط داخلی 29px،
   `stroke-width:1.8`، round). رنگ/حالت در بخش ۷.
2. **hero-copy** (فلکس ۱، ستونی با gap ‏2px):
   - عنوان (`#toggleTitle`): متن داینامیک (بخش ۷).
   - وضعیت اتصال (`.conn-status`): نقطهٔ 7px گرد + متن تک‌خط ellipsis.
   - badge کانفیگ (`#activeConfigBadge`): پیش‌فرض مخفی؛ فقط برای کانفیگ حسابی
     («هایو گیت») یا دستگاه ثبت‌شده («دستگاه ثبت‌شده · ‎8 کاراکتر fingerprint»).
   - تعداد دامنه (`#domainCount`): «N دامنه در تونل/پیش‌فرض/کش‌شده» فقط وقتی داده هست.
3. **سوییچ اصلی** (`.switch.switch-lg`، ‏56×32): ورودی چک‌باکس نامرئی + ترک + ناب 26px.
   روشن = گرادیان `--brand→--brand-2` و حرکت ناب 24px؛ در RTL آینه‌ای (از راست).

ردیف دوم (`.mode-row`): segmented دو بخشی «پروکسی | تونل (TUN)» (دکمهٔ فعال روشن‌تر)
و متن راهنمای حالت (`#modeHint`) که بسته به حالت/وضعیت پر یا مخفی می‌شود:
- پروکسی فعال و اعمال‌شده: «مسیریابی از طریق پروکسی سیستم (PAC)»
- تونل فعال: «مسیریابی از طریق TUN — …»
- تونل آماده/نیازمند ادمین/اعمال‌نشده: متن متناسب (بخش ۷)

ردیف ترافیک (`.traffic-row`، پیش‌فرض مخفی): فقط هنگام اتصال و پولینگ ترافیک.
«▲ آپلود/ثانیه» به رنگ برند، «▼ دانلود/ثانیه» به رنگ موفقیت، و «مجموع: X» در انتها.

آمار (`.stats`): گرید ۳ ستونه با نسبت `1fr 1fr 1.35fr` و جداکنندهٔ عمودی 1px
(اولین ستون بدون خط و بدون پدینگ شروع):
1. تعداد دامنه‌ها (`#statDomains`، عدد با جداکنندهٔ هزارگان یا `—`) + برچسب «دامنه»
2. عبور مستقیم (`#statBypass`) + برچسب «مستقیم»
3. سرور (`#statServer`، به‌صورت mono و تک‌خط، مقدار پیش‌فرض `—`) + برچسب «سرور»

متای دامنه (`.domain-meta`، داینامیک با JS): لینک «مشاهده لیست دامنه‌ها»
(آدرس سورس دامنه‌ها، در مرورگر/شِل خارجی باز می‌شود) + «آخرین به‌روزرسانی: ‏timestamp»
با `toLocaleString()`؛ ردیف wrap می‌شود.

دکمه‌های hero (`.hero-actions`، انتهای ردیف):
- «کپی لینک اتصال» — ghost کوچک؛ قبل از کپی، مودال هشدار اشتراک (لینک، کلید دسترسی است) نشان داده می‌شود.
- «به‌روزرسانی دامنه‌ها» — ghost کوچک؛ هنگام رفرش کلاس `refreshing` می‌گیرد (رنگ برند).

### 5.3 کارت خلاصهٔ هایو گیت (`#homeHaioGateCard`)

فقط وقتی کانفیگ از حساب هایو گیت آمده (`configSource === 'haiogate'` و لاگین و
`accountId` موجود) نمایش داده می‌شود؛ در غیر این صورت کاملاً `hidden` است.

- سربرگ: سمت شروع برچسب «هایو گیت» (10.5px/800/برند) و سمت پایان چیپ وضعیت
  (`#homeHgStatus`) — خنثی (`--surface-3`)، موفق (سبز)، هشدار (زرد)، بد (قرمز).
- بدنه (ستونی، gap ‏3px): نام پکیج (13px پررنگ) → نوار سهمیه (6px) →
  خط مصرف (`#homeHgUsage`، ‏11px) → متای سهمیه «used/total GB · ‎٪» (‏10.5px) → انقضا (‏10.5px).
- آستانهٔ رنگ نوار: کمتر از 85٪ سبز، ‏85–99٪ نارنجی، ‏100٪ قرمز (عرض با گذار 240ms).
- اکشن‌ها (انتهای ردیف، gap ‏6px): «تمدید» (primary کوچک، اگر اکانت نباشد مخفی)
  و «مدیریت اکانت» (ghost کوچک).
- حالت بدون اکانت در دسترس: نام = «حساب در دسترس نیست»، بقیه خالی، چیپ = ‏«—».

### 5.4 دسترسی سریع (`.section-title` + `.quick-grid`)

گرید دو ستونه با gap ‏10px؛ هر کارت قوی است (دکمه با استایل کارت):
آیکون 34×34 (پس‌زمینه `--brand-soft`، آیکون برند 18px) + ستون متن
(عنوان 11.5px/700 و زیرعنوان 10px/--muted، هر دو ellipsis تک‌خط).
Hover: دور برند، بلندشدن 1px به بالا (`translateY(-1px)`).

1. «لیست عبور مستقیم» — رفتن به تب Bypass؛ زیرعنوان = تعداد فعلی
   («‏N مستقیم» یا «هنوز خالی»).
2. «تنظیمات» — رفتن به تب Settings؛ زیرعنوان «موتور، پورت، پریست‌ها».
3. «ورود آیفون» — بازکردن مودال QR؛ زیرعنوان «اسکن QR در Streisand یا Happ».
   این کارت در ردیف دوم و **فقط ستون اول** قرار می‌گیرد (خانهٔ دوم خالی می‌ماند).

### 5.5 بنر خرید (`#buyBannerBtn`)

دکمهٔ تمام‌عرض: ایموجی سبد خرید (17px) + ستون متن («خرید پکیج جدید» برند 12px/800،
زیرعنوان «خرید و تمدید در همان برنامه» ـ ‏10px/--muted) + فلش «→» (‏15px برند).
پس‌زمینه گرادیان `--brand-soft → brand-2 با شفافیت ۱۰٪`، دور ‏color-mix برند ۲۲٪.
Hover: دور کامل برند + روشن‌تر شدن ۳٪. در RTL فلش آینه‌ای می‌شود.

---

## 6) آیکن‌ها

همهٔ SVGهای خطی با `fill:none; stroke:currentColor; stroke-width:1.8; stroke-linecap/linejoin:round`
(مگر آیکون تب‌ها که همان مشخصات را دارند). لیست:

| محل | آیکون | سایز رندر |
|---|---|---|
| orb وضعیت | سپر + تیک | 29px (≤380px: ‏25px) |
| کارت «عبور مستقیم» | فلش راست دوسر (←) | 18px |
| کارت «تنظیمات» | چرخ‌دنده | 18px |
| کارت «ورود آیفون» | QR | 18px |
| تب خانه | خانه | 19px |
| تب هایو گیت | کیسهٔ خرید | 19px |
| تب عبور مستقیم | سپر + تیک (مشابه orb) | 19px |
| تب تنظیمات | چرخ‌دنده | 19px |
| بنر خرید | ایموجی 🛒 (نه SVG) | 17px |
| هدر — تم | ماه / خورشید (وابسته به تم) | 16px |

در RTL برخی آیکون‌ها آینه‌ای می‌شوند: آیکون کارت‌ها، فلش بنر خرید، و جهت حرکت
ناب سوییچ (بخش ۷).

---

## 7) حالت‌ها و رفتار داینامیک

**عنوان hero** بر اساس وضعیت (به ترتیب اولویت در `main.js:811`):
1. نیاز به اجازهٔ پروکسی سیستم → `.consentNeeded`
2. حالت تونل فعال → `.tunActiveTitle`
3. پروکسی فعال → `.proxyActive`
4. در غیر این صورت → `.proxyDisabled`

**وضعیت اتصال** — تابع `setConn(state, text)` در `main.js:431` هم‌زمان این سه را تنظیم می‌کند:
`.conn-status.<state>`، `.conn-dot.<state>` و `orb[data-state]`.

| state | متن نمونه (fa) | رنگ متن و نقطه | orb |
|---|---|---|---|
| `off` | «برای شروع، پروکسی را روشن کنید» | `--muted` | خنثی: `--surface-2` + دور `--border` |
| `checking` | «در حال بررسی تونل…» | `--brand`، نقطه چشمک‌زن (1s) | برند با انیمیشن `softPulse` ‏1.6s |
| `connected` | «متصل — ترافیک از هایو عبور می‌کند» | `--success`، هالهٔ 3px دور نقطه | سبز: پس‌زمینه/دور/هالهٔ موفقیت |
| `failed` | «پروکسی سیستم اعمال نشد — …» | `--danger` | قرمز |
| `warn` | (متن هشدار) | `--warning` | (orb حالت warn جداگانه ندارد؛ از مقدار state می‌افتد) |

نکتهٔ مهم: اگر پروکسی «فعال» باشد ولی سیستم پروکسی/TUN واقعاً اعمال نشده باشد،
وضعیت هرگز «متصل» نشان داده نمی‌شود و state برابر `failed` می‌شود (`main.js:846`).

**نمایش مشروط عناصر:**
- `#trafficRow`: فقط هنگام اتصال فعال (با پولینگ آمار و رفرش لحظه‌ای اعداد).
- `#homeHaioGateCard`: فقط برای کانفیگ حسابی (بخش 5.3).
- `#activeConfigBadge`: فقط حسابی/دستگاهی (بخش 5.2).
- `#modeHint`: وقتی متنی ندارد `hidden` می‌شود.
- `#quickBypassCount`: «‏N مستقیم» یا «هنوز خالی».
- به‌روزرسانی عنوان/آمار/متا هنگام هر `loadStatus` از بک‌اند انجام می‌شود؛
  کارت هایو گیت هم از `portal` رفرش می‌شود.

**رفتار RTL (فارسی پیش‌فرض برنامه `fa` است):**
- جهت کلی سند با JS عوض می‌شود (`dir`)؛ چیدمان فلکس‌ها خودکار آینه‌ای می‌شود.
- سوییچ: ناب از سمت راست شروع و هنگام روشن‌شدن ‏24px به چپ حرکت می‌کند.
- آیکون‌های جهت‌دار (فلش کارت سریع، فلش بنر) با `scaleX(-1)` برعکس می‌شوند.
- اکشن‌های hero و کارت هایو گیت با `justify-content:flex-end` در سمت پایان ردیف می‌نشینند.

---

## 8) متن‌ها (fa / en)

| کلید | فارسی | English |
|---|---|---|
| `proxyDisabled` | پروکسی غیرفعال است | Proxy Disabled |
| `proxyActive` | پروکسی فعال است | Proxy Active |
| `tunActiveTitle` | تونل فعال است | Tunnel Active |
| `proxyOff` | برای شروع، پروکسی را روشن کنید | Turn on the proxy to get started |
| `checking` | در حال بررسی تونل… | Checking tunnel… |
| `connected` | متصل — ترافیک از هایو عبور می‌کند | Connected — traffic routes through Haio |
| `connectionModeProxy` | پروکسی | Proxy |
| `connectionModeTun` | تونل (TUN) | Tunnel (TUN) |
| `statDomains` | دامنه | Domains |
| `statBypass` | مستقیم | Direct |
| `statServer` | سرور | Server |
| `domainsLink` | مشاهده لیست دامنه‌ها | View domain list |
| `lastFetch` | آخرین به‌روزرسانی | Last updated |
| `quickActions` | دسترسی سریع | Quick actions |
| `bypassTitle` | لیست عبور مستقیم | Bypass list |
| `bypassCountLabel` | ‎{n} مستقیم | ‎{n} direct |
| `bypassNone` | هنوز خالی | None yet |
| `tabSettings` | تنظیمات | Settings |
| `quickSettingsHint` | موتور، پورت، پریست‌ها | Engine, port, presets |
| `iosQrTitle` | ورود آیفون | iPhone setup |
| `iosQrShort` | اسکن QR در Streisand یا Happ | Scan the QR in Streisand or Happ |
| `hgBuyNew` | خرید پکیج جدید | Buy new package |
| `hgBuyBannerSub` | خرید و تمدید در همان برنامه | Buy and renew inside the app |
| `hgCopyLink` | کپی لینک اتصال | Copy connection link |
| `refreshDomains` | به‌روزرسانی دامنه‌ها | Refresh domains |
| `hgTab` | هایو گیت | HaioGate |
| `hgRenew` | تمدید | Renew |
| `hgManageAccount` | مدیریت اکانت | Manage account |
| `transportProxy` | مسیریابی از طریق پروکسی سیستم (PAC) | Routed through the system proxy (PAC) |
| `trafficTotal` | مجموع | Total |
| `tabHome` | خانه | Home |
| `tabBypass` | عبور مستقیم | Bypass |

(برای `transportTun`، `tunReadyHint` و متن‌های خطا به `src/scripts/i18n.js` مراجعه شود.)

---

## 9) ریسپانسیو و موشن

- **عرض ≤380px:** پدینگ محتوا 12px، پدینگ hero ‏14px، orb ‏50px (SVG ‏25px)،
  عنوان hero ‏14.5px، پدینگ افقی stat ‏7px، دکمهٔ segmented ‏6px،
  لیبل تب‌بار 13.6px و آیکون تب 17px، نام برنامه در هدر 13.5px.
- **موشن:** ورود پنل `fadeUp` ‏0.22s؛ چشمک نقطهٔ وضعیت `blink` ‏1s؛
  تپش orb در حالت checking ‏`softPulse` ‏1.6s؛ انتقال سوییچ 0.22s؛
  کارت سریع hover با `translateY(-1px)` ‏0.15s؛ نوار سهمیه با گذار عرض 240ms.
- **کاهش حرکت:** با `prefers-reduced-motion` همهٔ انیمیشن/ترنزیشن‌ها تقریباً صفر می‌شوند.
- **حداقل پنجره:** ‏360×540؛ لیبل‌های طولانی تب‌بار و متن آمار با ellipsis تک‌خطی بریده می‌شوند.

---

## 10) مارکاپ استخراج‌شدهٔ تب خانه (عین سورس)

```html
<!-- HOME -->
<section class="view-panel" data-view="home" id="view-home" role="tabpanel" aria-labelledby="tab-home">
  <div class="hero" id="heroCard">
    <div class="hero-main">
      <div class="orb" id="statusOrb" data-state="off" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
          <path d="M12 3l7 3v5c0 4.6-3 8.4-7 10-4-1.6-7-5.4-7-10V6l7-3z"/>
          <path d="M9 12l2 2 4-4"/>
        </svg>
      </div>
      <div class="hero-copy">
        <h1 class="hero-title" id="toggleTitle" data-i18n="proxyDisabled">Proxy Disabled</h1>
        <div class="conn-status" id="connStatus" role="status" aria-live="polite">
          <span class="conn-dot" id="connDot"></span>
          <span class="conn-text" id="connText" data-i18n="proxyOff">Proxy is off</span>
        </div>
        <span class="config-badge hidden" id="activeConfigBadge"></span>
        <span class="hero-sub" id="domainCount"></span>
      </div>
      <label class="switch switch-lg">
        <input type="checkbox" id="proxyToggle" role="switch" data-i18n-title="toggleProxy" />
        <span class="track"></span>
      </label>
    </div>

    <div class="mode-row" id="modeRow">
      <div class="segmented mode-segmented" role="group" aria-label="Connection mode">
        <button type="button" id="modeProxyBtn" data-mode="proxy" data-i18n="connectionModeProxy">Proxy</button>
        <button type="button" id="modeTunBtn" data-mode="tun" data-i18n="connectionModeTun">Tunnel (TUN)</button>
      </div>
      <span class="mode-hint" id="modeHint"></span>
    </div>

    <div class="traffic-row hidden" id="trafficRow">
      <span class="traffic-item" id="trafficUpItem"><span class="traffic-arrow up">&#9650;</span><span id="trafficUp">0 B/s</span></span>
      <span class="traffic-item" id="trafficDownItem"><span class="traffic-arrow down">&#9660;</span><span id="trafficDown">0 B/s</span></span>
      <span class="traffic-total" id="trafficTotal"></span>
    </div>

    <div class="stats">
      <div class="stat">
        <span class="stat-value" id="statDomains">&mdash;</span>
        <span class="stat-label" data-i18n="statDomains">Domains</span>
      </div>
      <div class="stat">
        <span class="stat-value" id="statBypass">0</span>
        <span class="stat-label" data-i18n="statBypass">Direct</span>
      </div>
      <div class="stat stat-wide">
        <span class="stat-value mono" id="statServer">&mdash;</span>
        <span class="stat-label" data-i18n="statServer">Server</span>
      </div>
    </div>

    <div class="domain-meta" id="domainMeta"></div>
    <div class="hero-actions">
      <button class="btn ghost sm" id="btnCopyConfig" type="button" data-i18n="hgCopyLink">کپی لینک اتصال</button>
      <button class="btn ghost sm" id="btnRefreshDomains" type="button" data-i18n="refreshDomains">Refresh domains</button>
    </div>
  </div>

  <!-- HaioGate summary: shown when the applied config came from an account -->
  <div class="card hg-home-card hidden" id="homeHaioGateCard">
    <div class="hg-home-head">
      <span class="hg-home-badge" data-i18n="hgTab">هایو گیت</span>
      <span class="hg-chip" id="homeHgStatus">—</span>
    </div>
    <div class="hg-home-body">
      <strong id="homeHgName">—</strong>
      <div class="hg-quota-track" id="homeHgBar" role="progressbar" aria-valuemin="0" aria-valuemax="100"><span id="homeHgFill"></span></div>
      <span class="hg-home-usage" id="homeHgUsage"></span>
      <span class="hg-quota-meta" id="homeHgQuotaMeta"></span>
      <span class="hg-home-expiry" id="homeHgExpiry"></span>
    </div>
    <div class="hg-home-actions">
      <button class="btn primary sm" id="homeHgRenew" type="button" data-i18n="hgRenew">تمدید</button>
      <button class="btn ghost sm" id="homeHgManage" type="button" data-i18n="hgManageAccount">مدیریت اکانت</button>
    </div>
  </div>

  <div class="section-title"><span data-i18n="quickActions">Quick actions</span></div>
  <div class="quick-grid">
    <button class="quick-card" type="button" data-goto="bypass">
      <span class="quick-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
          <path d="M4 12h16"/><path d="M14 6l6 6-6 6"/>
        </svg>
      </span>
      <span class="quick-text">
        <strong data-i18n="bypassTitle">Bypass list</strong>
        <small id="quickBypassCount"></small>
      </span>
    </button>
    <button class="quick-card" type="button" data-goto="settings">
      <span class="quick-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
          <circle cx="12" cy="12" r="3"/>
          <path d="M19.4 15a1.7 1.7 0 0 0 .34 1.88l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06A1.7 1.7 0 0 0 15 19.4a1.7 1.7 0 0 0-1 1.55V21a2 2 0 1 1-4 0v-.09A1.7 1.7 0 0 0 9 19.4a1.7 1.7 0 0 0-1.88.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.6 15a1.7 1.7 0 0 0-1.55-1H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.6 9a1.7 1.7 0 0 0-.34-1.88l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-1.55V3a2 2 0 1 1 4 0v.09A1.7 1.7 0 0 0 15 4.6a1.7 1.7 0 0 0 1.88-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.7 1.7 0 0 0 19.4 9c.14.6.68 1.04 1.3 1.05H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1z"/>
        </svg>
      </span>
      <span class="quick-text">
        <strong data-i18n="tabSettings">Settings</strong>
        <small data-i18n="quickSettingsHint">Engine, port, presets</small>
      </span>
    </button>
    <button class="quick-card" type="button" id="iosQrBtn">
      <span class="quick-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
          <rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><path d="M14 14h3v3h-3zM20 14h1v1h-1zM14 20h1v1h-1zM18 18h3v3h-3z"/>
        </svg>
      </span>
      <span class="quick-text">
        <strong data-i18n="iosQrTitle">ورود آیفون</strong>
        <small data-i18n="iosQrShort">اسکن QR در Streisand یا Happ</small>
      </span>
    </button>
  </div>

  <button class="buy-banner" id="buyBannerBtn" type="button">
    <span class="buy-icon" aria-hidden="true">&#128722;</span>
    <span class="buy-text">
      <strong data-i18n="hgBuyNew">خرید پکیج جدید</strong>
      <small data-i18n="hgBuyBannerSub">خرید و تمدید در همان برنامه</small>
    </span>
    <span class="buy-arrow" aria-hidden="true">&rarr;</span>
  </button>
</section>
```

تب‌بار (برای کانتکست؛ آیکون‌ها و لیبل‌های این بخش در بخش ۵.۱ و ۶ توصیف شده‌اند)
در `src/index.html` خطوط 694–720 است.
هوک‌های JS که در بازطراحی نباید تغییر نام دهند:
`#heroCard #statusOrb #toggleTitle #connStatus #connDot #connText #activeConfigBadge
#domainCount #proxyToggle #modeRow #modeProxyBtn #modeTunBtn #modeHint #trafficRow
#trafficUpItem #trafficUp #trafficDownItem #trafficDown #trafficTotal #statDomains
#statBypass #statServer #domainMeta #btnCopyConfig #btnRefreshDomains
#homeHaioGateCard #homeHgStatus #homeHgName #homeHgBar #homeHgFill #homeHgUsage
#homeHgQuotaMeta #homeHgExpiry #homeHgRenew #homeHgManage #quickBypassCount
#iosQrBtn #buyBannerBtn` و تب‌ها: `#tab-home #tab-haiogate #tab-bypass #tab-settings`
(`data-tab` و `data-goto` برای ناوبری، `data-mode` برای پروکسی/تونل، `data-i18n` برای ترجمه).

---

## 11) CSS استخراج‌شدهٔ تب خانه (عین سورس، به ترتیب فایل)

توکن‌ها (روشن + تیرهٔ Artemis + pre-paint)، پایه، پوسته/هدر، محتوا، کارت و دکمهٔ
عمومی، hero و سوییچ، دسترسی سریع و بنر خرید، segmented/حالت/ترافیک، کارت هایو گیت،
تب‌بار، کی‌فریم‌ها و مدیاکوئری‌های مربوط:

```css
/* ============================================================
   HaioBypass — design tokens
   ============================================================ */

:root {
  color-scheme: light;

  --bg: #f4f6fb;
  --bg-glow: rgba(99, 102, 241, 0.08);
  --surface: #ffffff;
  --surface-2: #f1f5f9;
  --surface-3: #e5ebf4;
  --border: #e2e8f0;
  --border-strong: #cbd5e1;

  --text: #0f172a;
  --text-2: #475569;
  --muted: #7b8aa0;

  --brand: #5b5bd6;
  --brand-2: #8b5cf6;
  --brand-soft: rgba(91, 91, 214, 0.10);
  --brand-ring: rgba(91, 91, 214, 0.25);

  --success: #16a34a;
  --success-soft: rgba(22, 163, 74, 0.10);
  --danger: #dc2626;
  --danger-soft: rgba(220, 38, 38, 0.08);
  --warning: #d97706;

  --shadow: 0 1px 2px rgba(15, 23, 42, 0.04), 0 10px 28px -14px rgba(15, 23, 42, 0.18);
  --shadow-sm: 0 1px 2px rgba(15, 23, 42, 0.05);
  --radius: 16px;
  --radius-sm: 10px;

  --header: linear-gradient(135deg, #4f46e5 0%, #7c3aed 55%, #9333ea 100%);
  --header-glow: radial-gradient(circle at 82% -20%, rgba(255, 255, 255, 0.28), transparent 55%);

  --font: 'Vazirmatn Variable', 'Vazirmatn', 'Vazir', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
  --mono: ui-monospace, SFMono-Regular, Menlo, Consolas, 'Liberation Mono', monospace;
}

/* Dark theme — Artemis Support Chat dark palette
   (source: artemis-support-chat-dark-theme.css, mapped onto the
   HaioBypass token names; Artemis-native names kept as aliases). */
[data-theme='dark'] {
  color-scheme: dark;

  --bg: #0b0d12;
  --bg-glow: rgba(124, 140, 255, 0.12);
  --surface: #12151d;
  --surface-2: #171a23;
  --surface-3: #1d212c;
  --border: rgba(255, 255, 255, 0.08);
  --border-strong: rgba(255, 255, 255, 0.15);

  --text: #eef1f8;
  --text-2: #c0c6d4;
  --muted: #8b92a5;
  --faint: #646b7d;

  --brand: #7c8cff;
  --brand-2: #6b7cff;
  --brand-soft: rgba(124, 140, 255, 0.16);
  --brand-ring: rgba(124, 140, 255, 0.32);

  --success: #34d399;
  --success-soft: rgba(52, 211, 153, 0.12);
  --danger: #fb7185;
  --danger-soft: rgba(251, 113, 133, 0.12);
  --warning: #fbbf24;
  --warning-soft: rgba(251, 191, 36, 0.12);

  --shadow: 0 14px 36px -10px rgba(0, 0, 0, 0.65), 0 2px 8px rgba(0, 0, 0, 0.35);
  --shadow-sm: 0 1px 2px rgba(0, 0, 0, 0.4);

  --radius: 14px;
  --radius-sm: 10px;

  --header: linear-gradient(135deg, #1d212c 0%, #12151d 55%, #171a23 100%);
  --header-glow: radial-gradient(circle at 82% -20%, rgba(124, 140, 255, 0.32), transparent 55%);

  /* Artemis-native aliases */
  --line: rgba(255, 255, 255, 0.08);
  --line-strong: rgba(255, 255, 255, 0.15);
  --accent: #7c8cff;
  --accent-hover: #6b7cff;
  --accent-soft: rgba(124, 140, 255, 0.16);
  --accent-line: rgba(124, 140, 255, 0.32);
  --ok: #34d399;
  --ok-bg: rgba(52, 211, 153, 0.12);
  --warn: #fbbf24;
  --warn-bg: rgba(251, 191, 36, 0.12);
  --neutral: #94a3b8;
  --neutral-bg: rgba(148, 163, 184, 0.12);
  --note-bg: rgba(251, 191, 36, 0.10);
  --note-line: rgba(251, 191, 36, 0.30);
  --note-text: #fbbf24;
  --online: #34d399;
  --shadow-1: 0 1px 2px rgba(0, 0, 0, 0.4);
  --shadow-pop: 0 14px 36px -10px rgba(0, 0, 0, 0.65), 0 2px 8px rgba(0, 0, 0, 0.35);
  --ease: cubic-bezier(0.2, 0.7, 0.2, 1);
  --sp-1: 4px;
  --sp-2: 8px;
  --sp-3: 12px;
  --sp-4: 16px;
  --sp-5: 20px;
  --sp-6: 24px;
  --r-sm: 8px;
  --r-md: 10px;
  --r-lg: 14px;
  --r-xl: 18px;
  --list-w: 330px;
  --info-w: 310px;
}

/* Avoid a white flash before the theme script runs. */
@media (prefers-color-scheme: dark) {
  :root:not([data-theme]) {
    color-scheme: dark;
    --bg: #0b0d12;
    --surface: #12151d;
    --surface-2: #171a23;
    --surface-3: #1d212c;
    --border: rgba(255, 255, 255, 0.08);
    --border-strong: rgba(255, 255, 255, 0.15);
    --text: #eef1f8;
    --text-2: #c0c6d4;
    --muted: #8b92a5;
    --faint: #646b7d;
    --brand: #7c8cff;
    --brand-2: #6b7cff;
    --brand-soft: rgba(124, 140, 255, 0.16);
    --brand-ring: rgba(124, 140, 255, 0.32);
    --success: #34d399;
    --success-soft: rgba(52, 211, 153, 0.12);
    --danger: #fb7185;
    --danger-soft: rgba(251, 113, 133, 0.12);
    --warning: #fbbf24;
    --warning-soft: rgba(251, 191, 36, 0.12);
    --shadow: 0 14px 36px -10px rgba(0, 0, 0, 0.65), 0 2px 8px rgba(0, 0, 0, 0.35);
    --header: linear-gradient(135deg, #1d212c 0%, #12151d 55%, #171a23 100%);
  }
}

*, *::before, *::after {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

html, body {
  height: 100%;
}

body {
  background: var(--bg);
  color: var(--text);
  font-family: var(--font);
  font-size: 13px;
  line-height: 1.45;
  overflow: hidden;
  -webkit-font-smoothing: antialiased;
  text-rendering: optimizeLegibility;
}

button, input, textarea, select {
  font: inherit;
  color: inherit;
}

button {
  cursor: pointer;
}

a {
  color: var(--brand);
}

.hidden { display: none !important; }

.mono {
  font-family: var(--mono);
  direction: ltr;
  unicode-bidi: isolate;
}

:focus-visible {
  outline: 2px solid var(--brand);
  outline-offset: 2px;
}

::selection {
  background: var(--brand-soft);
}

/* ============================================================
   Shell & header
   ============================================================ */

.app-shell {
  height: 100vh;
  display: flex;
  flex-direction: column;
  position: relative;
  background:
    radial-gradient(circle at 0% 0%, var(--bg-glow), transparent 42%),
    var(--bg);
}

.app-header {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 12px 16px;
  padding-top: calc(12px + env(safe-area-inset-top));
  background: var(--header);
  background-image: var(--header-glow), var(--header);
  color: #fff;
  box-shadow: 0 6px 24px -12px rgba(49, 46, 129, 0.65);
  position: relative;
  z-index: 10;
}

.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.logo-img {
  width: 38px;
  height: 38px;
  object-fit: contain;
  border-radius: 11px;
  background: rgba(255, 255, 255, 0.14);
  padding: 4px;
  flex-shrink: 0;
}

.brand-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.app-name {
  font-size: 15px;
  font-weight: 800;
  letter-spacing: -0.2px;
  line-height: 1.2;
  white-space: nowrap;
}

.version-badge {
  font-size: 10px;
  font-weight: 600;
  color: rgba(255, 255, 255, 0.72);
  line-height: 1.2;
}

.header-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.icon-btn {
  width: 30px;
  height: 30px;
  border-radius: 9px;
  border: 1px solid rgba(255, 255, 255, 0.22);
  background: rgba(255, 255, 255, 0.12);
  color: #fff;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  transition: background 0.2s, transform 0.15s;
}

.icon-btn:hover { background: rgba(255, 255, 255, 0.22); }

.icon-btn:active { transform: scale(0.95); }

.icon-btn svg { width: 16px; height: 16px; }

/* Show one icon depending on the effective theme. */
.icon-sun { display: none; }

[data-theme='dark'] .icon-sun { display: block; }

[data-theme='dark'] .icon-moon { display: none; }

.lang-toggle {
  height: 30px;
  min-width: 34px;
  padding: 0 9px;
  border-radius: 9px;
  border: 1px solid rgba(255, 255, 255, 0.22);
  background: rgba(255, 255, 255, 0.12);
  color: #fff;
  font-size: 11px;
  font-weight: 800;
  letter-spacing: 0.3px;
  transition: background 0.2s;
}

.lang-toggle:hover { background: rgba(255, 255, 255, 0.22); }

.status-badge {
  font-size: 9.5px;
  font-weight: 800;
  letter-spacing: 1px;
  padding: 4px 9px;
  border-radius: 999px;
  background: rgba(0, 0, 0, 0.22);
  color: rgba(255, 255, 255, 0.72);
  border: 1px solid rgba(255, 255, 255, 0.2);
  transition: background 0.25s, color 0.25s;
  line-height: 1;
}

.status-badge.on {
  background: rgba(34, 197, 94, 0.28);
  color: #86efac;
  border-color: rgba(134, 239, 172, 0.45);
}

/* ============================================================
   Content / views
   ============================================================ */

.content {
  flex: 1;
  overflow-y: auto;
  overflow-x: hidden;
  padding: 16px;
}

/* Hide scrollbars everywhere but keep scrolling ability
   (wheel / touch / keyboard / programmatic scroll still work):
   covers .content, .per-app-running-list, textareas and any
   other scrollable region. */
* {
  scrollbar-width: none;
  -ms-overflow-style: none;
}

*::-webkit-scrollbar { display: none; width: 0; height: 0; }

.view-panel {
  max-width: 560px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  gap: 14px;
  animation: fadeUp 0.22s ease both;
}

.section-title {
  margin: 4px 2px -4px;
  font-size: 10.5px;
  font-weight: 800;
  letter-spacing: 0.8px;
  text-transform: uppercase;
  color: var(--muted);
}

/* ============================================================
   Cards, fields, buttons
   ============================================================ */

.card {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 14px;
  box-shadow: var(--shadow-sm);
}

.card.list {
  padding: 0;
  overflow: hidden;
}

.btn {
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  padding: 9px 15px;
  font-size: 12px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 7px;
  white-space: nowrap;
  transition: transform 0.12s, filter 0.18s, background 0.18s, border-color 0.18s, color 0.18s;
}

.btn:active { transform: translateY(1px); }

.btn:disabled { opacity: 0.55; cursor: not-allowed; transform: none; }

.btn.primary {
  color: #fff;
  background: linear-gradient(135deg, var(--brand), var(--brand-2));
  box-shadow: 0 6px 18px -8px color-mix(in srgb, var(--brand) 75%, transparent);
}

.btn.primary:hover:not(:disabled) { filter: brightness(1.07); }

.btn.ghost {
  color: var(--text-2);
  background: var(--surface-2);
  border-color: var(--border);
}

.btn.ghost:hover:not(:disabled) {
  color: var(--text);
  border-color: var(--border-strong);
}

.btn.danger {
  width: 100%;
  color: var(--danger);
  background: var(--danger-soft);
  border-color: color-mix(in srgb, var(--danger) 30%, transparent);
}

.btn.danger:hover:not(:disabled) {
  background: var(--danger);
  color: #fff;
  border-color: transparent;
}

.btn.sm { padding: 6px 11px; font-size: 11px; border-radius: 9px; }

.btn.danger.confirming { background: var(--danger); color: #fff; }

/* ============================================================
   Home hero
   ============================================================ */

.hero {
  background:
    radial-gradient(circle at 92% 0%, var(--brand-soft), transparent 46%),
    var(--surface);
  border: 1px solid var(--border);
  border-radius: 20px;
  padding: 16px;
  box-shadow: var(--shadow);
}

.hero-main {
  display: flex;
  align-items: center;
  gap: 12px;
}

.orb {
  width: 58px;
  height: 58px;
  flex-shrink: 0;
  border-radius: 50%;
  display: grid;
  place-items: center;
  color: var(--muted);
  background: var(--surface-2);
  border: 1px solid var(--border);
  transition: color 0.25s, background 0.25s, border-color 0.25s, box-shadow 0.25s;
}

.orb svg { width: 29px; height: 29px; }

.orb[data-state='connected'] {
  color: var(--success);
  background: var(--success-soft);
  border-color: color-mix(in srgb, var(--success) 35%, transparent);
  box-shadow: 0 0 0 6px color-mix(in srgb, var(--success) 9%, transparent);
}

.orb[data-state='checking'] {
  color: var(--brand);
  background: var(--brand-soft);
  border-color: color-mix(in srgb, var(--brand) 35%, transparent);
  animation: softPulse 1.6s ease-in-out infinite;
}

.orb[data-state='failed'] {
  color: var(--danger);
  background: var(--danger-soft);
  border-color: color-mix(in srgb, var(--danger) 35%, transparent);
}

.hero-copy {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.hero-title {
  font-size: 16px;
  font-weight: 800;
  letter-spacing: -0.2px;
  line-height: 1.25;
}

.hero-sub {
  font-size: 10.5px;
  color: var(--muted);
  min-height: 13px;
}

/* Which credential is applied: manual, HaioGate account or enrolled device. */
.config-badge {
  align-self: flex-start;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 8px;
  border-radius: 999px;
  border: 1px solid var(--brand-ring);
  background: var(--brand-soft);
  color: var(--brand);
  font-size: 9.5px;
  font-weight: 600;
  direction: ltr;
  unicode-bidi: plaintext;
}

.conn-status {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  font-weight: 500;
  color: var(--muted);
  min-width: 0;
}

.conn-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.conn-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--muted);
  flex-shrink: 0;
}

.conn-status.checking { color: var(--brand); }

.conn-dot.checking { background: var(--brand); animation: blink 1s infinite; }

.conn-status.connected { color: var(--success); }

.conn-dot.connected {
  background: var(--success);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--success) 18%, transparent);
}

.conn-status.failed { color: var(--danger); }

.conn-dot.failed { background: var(--danger); }

.conn-status.warn { color: var(--warning); }

.conn-dot.warn { background: var(--warning); }

.stats {
  display: grid;
  grid-template-columns: 1fr 1fr 1.35fr;
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--border);
}

.stat {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding: 0 10px;
  border-left: 1px solid var(--border);
}

.stat:first-child { border-left: 0; padding-left: 0; }

.stat-value {
  font-size: 16px;
  font-weight: 800;
  letter-spacing: -0.2px;
  line-height: 1.2;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.stat-value.mono { font-size: 11px; font-weight: 600; }

.stat-label {
  font-size: 9.5px;
  font-weight: 700;
  letter-spacing: 0.55px;
  text-transform: uppercase;
  color: var(--muted);
}

.domain-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px 10px;
  margin-top: 10px;
  min-height: 0;
}

.domain-link {
  font-size: 10.5px;
  font-weight: 600;
  color: var(--brand);
  text-decoration: none;
  border-bottom: 1px dashed var(--brand-ring);
}

.domain-link:hover { color: var(--brand-2); }

.domain-fetch-time {
  font-size: 10px;
  color: var(--muted);
}

.hero-actions {
  display: flex;
  justify-content: flex-end;
  margin-top: 10px;
}

/* ============================================================
   Switches
   ============================================================ */

.switch {
  position: relative;
  width: 46px;
  height: 27px;
  flex-shrink: 0;
  display: inline-block;
}

.switch input {
  position: absolute;
  opacity: 0;
  width: 100%;
  height: 100%;
  margin: 0;
  cursor: pointer;
}

.track {
  position: absolute;
  inset: 0;
  border-radius: 999px;
  background: var(--surface-3);
  border: 1px solid var(--border-strong);
  pointer-events: none;
  transition: background 0.22s, border-color 0.22s;
}

.track::after {
  content: '';
  position: absolute;
  width: 21px;
  height: 21px;
  top: 2px;
  left: 2px;
  border-radius: 50%;
  background: #fff;
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.25);
  transition: transform 0.22s cubic-bezier(0.4, 0, 0.2, 1);
}

.switch input:checked + .track {
  background: linear-gradient(135deg, var(--brand), var(--brand-2));
  border-color: transparent;
}

[dir='rtl'] .track::after {
  left: auto;
  right: 2px;
}

.switch input:checked + .track::after { transform: translateX(19px); }

[dir='rtl'] .switch input:checked + .track::after { transform: translateX(-19px); }

.switch input:focus-visible + .track {
  outline: 2px solid var(--brand);
  outline-offset: 2px;
}

.switch input:disabled { cursor: not-allowed; }

.switch input:disabled + .track { opacity: 0.55; }

.switch-lg { width: 56px; height: 32px; }

.switch-lg .track::after { width: 26px; height: 26px; }

.switch-lg input:checked + .track::after { transform: translateX(24px); }

[dir='rtl'] .switch-lg input:checked + .track::after { transform: translateX(-24px); }

/* ============================================================
   Quick actions & buy banner
   ============================================================ */

.quick-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}

.quick-card {
  display: flex;
  align-items: center;
  gap: 10px;
  text-align: start;
  padding: 12px;
  border-radius: 14px;
  border: 1px solid var(--border);
  background: var(--surface);
  box-shadow: var(--shadow-sm);
  transition: border-color 0.18s, transform 0.15s, background 0.18s;
  min-width: 0;
}

.quick-card:hover {
  border-color: var(--brand-ring);
  background: var(--surface);
  transform: translateY(-1px);
}

.quick-icon {
  width: 34px;
  height: 34px;
  flex-shrink: 0;
  border-radius: 10px;
  display: grid;
  place-items: center;
  color: var(--brand);
  background: var(--brand-soft);
}

.quick-icon svg { width: 18px; height: 18px; }

[dir='rtl'] .quick-icon svg { transform: scaleX(-1); }

.quick-text {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.quick-text strong {
  font-size: 11.5px;
  font-weight: 700;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.quick-text small {
  font-size: 10px;
  color: var(--muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.buy-banner {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 12px 14px;
  border-radius: 14px;
  border: 1px solid color-mix(in srgb, var(--brand) 22%, transparent);
  background: linear-gradient(135deg, var(--brand-soft), color-mix(in srgb, var(--brand-2) 10%, transparent));
  text-decoration: none;
  text-align: start;
  color: inherit;
  font: inherit;
  transition: border-color 0.18s, filter 0.18s;
}

.buy-banner:hover { border-color: var(--brand-ring); filter: brightness(1.03); }

.buy-icon { font-size: 17px; }

.buy-text {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 0;
}

.buy-text strong { font-size: 12px; font-weight: 800; color: var(--brand); }

.buy-text small { font-size: 10px; color: var(--muted); }

.buy-arrow { font-size: 15px; color: var(--brand); }

[dir='rtl'] .buy-arrow { transform: scaleX(-1); }

.segmented {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 3px;
  border-radius: 10px;
  background: var(--surface-2);
  border: 1px solid var(--border);
  flex-shrink: 0;
}

.segmented button {
  border: 0;
  background: transparent;
  color: var(--muted);
  font-size: 10.5px;
  font-weight: 600;
  padding: 4px 8px;
  border-radius: 7px;
  transition: background 0.18s, color 0.18s;
}

.segmented button:hover { color: var(--text); }

.segmented button.active {
  background: var(--surface);
  color: var(--brand);
  box-shadow: var(--shadow-sm);
}

.mode-row {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 12px;
  flex-wrap: wrap;
}

.mode-segmented button {
  font-size: 11.5px;
  padding: 5px 12px;
}

.mode-hint {
  font-size: 11.5px;
  color: var(--muted);
  flex: 1;
  min-width: 140px;
}

.traffic-row {
  display: flex;
  align-items: center;
  gap: 14px;
  margin-top: 8px;
  font-size: 11.5px;
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}

.traffic-item {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.traffic-arrow {
  font-size: 9px;
}

.traffic-arrow.up { color: var(--brand); }

.traffic-arrow.down { color: var(--success); }

.traffic-total {
  margin-inline-start: auto;
}

/* ============================================================
   Bottom tabs
   ============================================================ */

.tabbar {
  flex-shrink: 0;
  display: flex;
  align-items: stretch;
  gap: 4px;
  padding: 6px 8px;
  padding-bottom: calc(6px + env(safe-area-inset-bottom));
  background: var(--surface);
  border-top: 1px solid var(--border);
  box-shadow: 0 -8px 24px -18px rgba(15, 23, 42, 0.35);
  z-index: 20;
}

.tab-btn {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 2px;
  padding: 7px 4px 5px;
  border: 0;
  border-radius: 12px;
  background: transparent;
  color: var(--muted);
  transition: background 0.18s, color 0.18s;
}

.tab-btn svg { width: 19px; height: 19px; }

.tab-btn span {
  font-size: 14.8px;
  font-weight: 700;
  letter-spacing: 0.1px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 100%;
}

.tab-btn:hover { color: var(--text-2); background: var(--surface-2); }

.tab-btn.active {
  color: var(--brand);
  background: var(--brand-soft);
}

@keyframes blink { 0%, 100% { opacity: 1; } 50% { opacity: 0.3; } }

@keyframes softPulse {
  0%, 100% { box-shadow: 0 0 0 0 color-mix(in srgb, var(--brand) 16%, transparent); }
  50% { box-shadow: 0 0 0 7px color-mix(in srgb, var(--brand) 5%, transparent); }
}

@keyframes fadeUp {
  from { opacity: 0; transform: translateY(5px); }
  to { opacity: 1; transform: translateY(0); }
}

/* ============================================================
   Responsive & accessibility
   ============================================================ */

@media (max-width: 380px) {
  .content { padding: 12px; }
  .app-header { padding-inline: 12px; }
  .hero { padding: 14px; }
  .orb { width: 50px; height: 50px; }
  .orb svg { width: 25px; height: 25px; }
  .hero-title { font-size: 14.5px; }
  .stat { padding-inline: 7px; }
  .segmented button { padding-inline: 6px; }
}

@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after {
    animation-duration: 0.001ms !important;
    animation-iteration-count: 1 !important;
    transition-duration: 0.001ms !important;
    scroll-behavior: auto !important;
  }
}

.account-path .btn { margin-top: 2px; }

.btn.block { width: 100%; justify-content: center; }

/* --- Home HaioGate summary -------------------------------- */

.hg-home-card {
  display: flex;
  flex-direction: column;
  gap: 8px;
  border-color: var(--brand-ring);
}

.hg-home-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.hg-home-badge {
  font-size: 10.5px;
  font-weight: 800;
  color: var(--brand);
}

.hg-home-body {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.hg-home-body strong { font-size: 13px; }

.hg-home-usage { font-size: 11px; color: var(--text-2); }

.hg-home-expiry { font-size: 10.5px; color: var(--muted); }

.hg-home-actions { display: flex; justify-content: flex-end; gap: 6px; }

.hg-quota-track {
  height: 6px;
  border-radius: 999px;
  background: rgba(148, 163, 184, 0.22);
  overflow: hidden;
  margin: 2px 0 1px;
}

.hg-quota-track > span {
  display: block;
  height: 100%;
  width: 0;
  border-radius: inherit;
  background: linear-gradient(90deg, #22c55e, #16a34a);
  transition: width 240ms ease;
}

.hg-quota-track.warn > span { background: linear-gradient(90deg, #f59e0b, #d97706); }

.hg-quota-track.bad > span { background: linear-gradient(90deg, #ef4444, #dc2626); }

.hg-quota-meta { font-size: 10.5px; color: var(--muted); }

.hg-badge,
.hg-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
  padding: 2px 7px;
  border-radius: 999px;
  background: var(--surface-3);
  color: var(--text-2);
  font-size: 9.5px;
  font-weight: 800;
  white-space: nowrap;
}

.hg-badge.ok,
.hg-chip.ok { background: var(--success-soft); color: var(--success); }

.hg-badge.warn,
.hg-chip.warn { background: color-mix(in srgb, var(--warning) 14%, transparent); color: var(--warning); }

.hg-chip.bad { background: var(--danger-soft); color: var(--danger); }

.hg-chip.legacy { background: var(--brand-soft); color: var(--brand); }

.hg-section-head .section-title { margin: 0; }

.hg-action-row .btn { flex: 1; }

/* --- Four-tab bar & small screens ------------------------- */

.tab-btn span { font-size: 14.2px; letter-spacing: 0; }

.tabbar { gap: 2px; padding-inline: 6px; }

@media (max-width: 380px) {
  .tab-btn span { font-size: 13.6px; }
  .tab-btn svg { width: 17px; height: 17px; }
  .hg-member-form { grid-template-columns: 1fr; }
  .hg-member-form .btn { width: 100%; }
  .account-chip { max-width: 64px; padding-inline: 7px; }
  .app-name { font-size: 13.5px; }
}
```
