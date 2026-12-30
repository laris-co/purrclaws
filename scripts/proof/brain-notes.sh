#!/bin/bash
# A made-up bakery's notes, in English and Thai, for the brain's pictures:  brain-notes.sh <folder>
set -euo pipefail
cd "$(mkdir -p "$1" && cd "$1" && pwd)"
n() { mkdir -p "ψ/$(dirname "$1")"; printf '%s\n' "$2" > "ψ/$1"; }
printf '# Mali\n\nMali answers the customers of the River Street bakery on the web page and keeps its books.\n' > README.md
i=0
while IFS='|' read -r room file title text; do
  [ -n "$room" ] || continue
  i=$((i + 1))
  n "$room/$(printf '2026-%02d-%02d' $((i % 11 + 1)) $((i * 7 % 27 + 1)))_$file.md" "# $title

$text"
done <<'NOTES'
recipes|sourdough|Sourdough starter|Feed the sourdough starter twice a day with equal flour and water. Bake the loaf at 230 degrees for forty minutes, with steam in the oven for the first ten.
recipes|croissant|Croissant dough|The croissant dough rests overnight in the cold room. Fold the butter in three times, and bake at 200 degrees until the layers open.
recipes|rye|Rye loaf|The rye loaf needs a wetter dough and a longer bake: sixty minutes at 210 degrees. Let the loaf rest a day before slicing.
recipes|bagel|Bagels|Boil each bagel for one minute before the oven. Malt in the water gives the crust its shine.
recipes|cake|Birthday cake|A birthday cake is ordered two days ahead. Sponge first, then cream, then fruit from the market.
recipes|oven|The new oven|The new oven runs ten degrees hotter than the old one. Lower the oven for every loaf until the thermostat is changed.
recipes|flour|Flour|Strong flour for loaves, soft flour for cake. The mill delivers flour every second Monday.
recipes|starter|A sleepy starter|When the starter smells of vinegar, feed it three times in one day and keep it warm near the oven.
shop|opening|Opening hours|The shop opens at seven and closes at five. On Sundays the shop stays closed.
shop|prices|Prices|A sourdough loaf costs 6.50, a croissant 2.80, a bagel 1.90. Regular customers get ten percent off.
shop|orders|Orders for the weekend|Weekend orders close on Thursday evening. Write the name and the phone number of the customer on every order.
shop|allergy|Allergies|Every customer who asks about nuts gets the allergy sheet. The croissant has almonds on Fridays.
shop|van|Delivery van|Tom drives the delivery van on Tuesdays and Fridays. The van needs new tyres before winter.
shop|cafes|Cafes we deliver to|The delivery van stops at three cafes: Harbour, Linden and the Station cafe. Each cafe pays at the end of the month.
shop|complaint|A complaint|A customer got a burnt loaf. We gave the money back and a free cake, and the customer came again.
shop|till|The till|When the till freezes, hold the green button for ten seconds. The till keeps the open order.
website|deploy|Deploying the website|We deploy the website every Friday after closing, from the release branch. The deploy takes four minutes.
website|rollback|Roll back a release|To roll back a release, revert the merge commit on the release branch and deploy the website again. Then tell the team in the chat room.
website|domain|Domain name|The domain name is paid until next March. The reminder goes to Ann and to the website mailbox.
website|photos|Photos|Photos on the website are at most 200 KB. Take them by the window in the morning light.
website|outage|The outage in May|The website was down for an hour because the disk was full of logs. Since then the logs are cut every night.
website|backup|Backups|The website and its orders are backed up every night at two. A restore was tried in June and took nine minutes.
website|form|Order form|The order form on the website sends each order to the shop's printer. When the printer is off, the order waits.
website|speed|A slow page|The menu page was slow because of one large photo. Smaller photos made the page load in half a second.
people|ann|Ann|Ann owns the bakery and decides about prices. She likes short messages in the morning.
people|tom|Tom|Tom is Ann's brother. He drives the van and repairs the oven when it stops.
people|june|June|June bakes at night from one to seven. She wrote most of the recipes for loaves.
people|training|Training a new baker|A new baker works two weeks beside June: first bagels, then loaves, then croissants.
people|holidays|Holidays|In August the bakery closes for two weeks. June takes her holidays then, Tom goes in October.
money|rent|Rent|The rent of the shop is due on the first of the month. It goes up in January.
money|supplier|Suppliers|The mill, the dairy and the market send an invoice each month. Pay the mill first: they give two percent off.
money|tax|Tax|The tax papers go to the accountant in the second week of April, with every invoice of the year.
money|cafes|Cafe invoices|Send each cafe its invoice on the last day of the month. Linden pays late: call them after ten days.
money|butter|Butter got dearer|Butter went up by a fifth, so a croissant costs more to make than we thought. Ann changes the price in spring.
ภาษาไทย|แมว|แมวของร้าน|แมวของร้านชื่อมะลิ ชอบนอนบนกล่องกระดาษหลังเคาน์เตอร์ และกินปลาทูตอนเช้า
ภาษาไทย|ราคา|ราคาขนมปัง|ขนมปังโฮลวีตก้อนละ 120 บาท ครัวซองต์ชิ้นละ 65 บาท ลูกค้าประจำลดสิบเปอร์เซ็นต์
ภาษาไทย|น้ำท่วม|น้ำท่วมโกดัง|เดือนตุลาคมน้ำท่วมโกดังสองครั้ง ให้ย้ายแป้งและน้ำตาลขึ้นชั้นบนก่อนฝนมา
ภาษาไทย|ย้อนกลับ|ย้อนกลับเว็บไซต์|ถ้าเว็บไซต์พังหลังอัปเดต ให้ย้อนกลับไปเวอร์ชันก่อนหน้า แล้วแจ้งทีมในห้องแชท
ภาษาไทย|แป้ง|สั่งแป้ง|สั่งแป้งทุกวันจันทร์เว้นจันทร์ โรงโม่ส่งแป้งถึงร้านก่อนเที่ยง เก็บแป้งในโกดังชั้นบน
ภาษาไทย|ลูกค้า|ลูกค้าประจำ|ลูกค้าประจำชื่อป้าสมศรี มาทุกเช้า ซื้อขนมปังโฮลวีตหนึ่งก้อนกับครัวซองต์สองชิ้น
ภาษาไทย|เตาอบ|เตาอบใหม่|เตาอบใหม่ร้อนกว่าเตาเก่าสิบองศา อบขนมปังให้ลดไฟลงจนกว่าช่างจะเปลี่ยนตัววัดอุณหภูมิ
NOTES
echo "$i notes in $PWD/ψ"
