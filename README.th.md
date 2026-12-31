# purrclaws

[English](README.md) · **ภาษาไทย**

purrclaws คือหน้าเว็บสำหรับคุยกับ AI agent ของคุณเอง สั่งงาน เปิดห้องให้คุยกันทั้งทีม หรือเข้า terminal ของมันก็ได้ ใช้ได้ทั้งจากคอมและมือถือ
ตัว agent รันบน [thClaws](https://github.com/thClaws/thClaws) หรือ [omp](https://github.com/can1357/oh-my-pi) ทั้งคู่ใช้โมเดล GLM
ผ่าน key ของ [Z.ai](https://z.ai) อันเดียว ที่เหลือทั้งหมดอยู่ในเครื่องคุณ ใน container ตัวเดียว

![หน้าทีมภาษาไทย แมวห้าตัว แต่ละตัวมีหน้าที่และ engine ของตัวเอง](docs/proof/13-docs/team-th.png)

## ติดตั้ง

ต้องมี Docker 28 ขึ้นไปที่มี `docker compose` (ต่ำกว่า 28 เครื่องอื่นในวงเดียวกันจะ
[เข้าถึง port](https://docs.docker.com/engine/network/port-publishing/) ที่ตั้งใจเปิดให้แค่เครื่องนี้ได้) กับ API key จาก Z.ai
เราลองแล้วบน Linux ทั้ง x86-64 และ ARM ส่วน Docker บน Mac ยังไม่ได้ลอง ถ้าใช้ Mac ให้[รันแบบไม่มี container](README.md#without-a-container)

```bash
git clone https://github.com/laris-co/purrclaws.git && cd purrclaws
(umask 077; cat > secrets/glm_key)              # วาง key กด Enter แล้วกด Ctrl-D
docker compose up -d --build --wait             # ครั้งแรกต้อง compile ราว 10 นาที ใช้ RAM 4 GB
docker compose logs | grep pair= | tail -1      # ได้ลิงก์มา เปิดใน browser บนเครื่องนี้
```

เปิดลิงก์ครั้งเดียว browser นั้นก็เข้าได้ไปอีกหนึ่งปี หลังจากนั้นเข้าที่ <http://127.0.0.1:4747> ได้เลย ลิงก์นี้ใครเปิดก็ได้เป็น admin
เก็บให้ดีเหมือนเก็บรหัสผ่าน ถ้าหลุดไปแล้ว คำสั่งนี้จะออกลิงก์ใหม่ให้ และ browser ทุกตัวที่ใช้ลิงก์เก่าจะหลุดหมด

```bash
docker compose exec purrclaws purrbot pair --new
```

ถ้าลงบน server ที่ไม่มีจอ ให้รัน `ssh -L 4747:127.0.0.1:4747 <server>` ที่เครื่องคุณก่อน แล้วค่อยเปิดลิงก์ที่เครื่องนั้น

| ถ้าเจอ | ให้ทำ |
|---|---|
| `bind source path does not exist: …/secrets/glm_key` | ยังไม่มี key รันคำสั่งที่สอง แล้วรันคำสั่งที่สาม |
| `port is already allocated`, `address already in use` | `echo PURRCLAWS_PORT=4750 >> .env` แล้วรันคำสั่งที่สามอีกครั้ง |
| แชตตอบว่า `401` หรือ `no API key found` | key ผิดหรือว่างอยู่ รันคำสั่งที่สองใหม่ แล้ว `docker compose restart` |
| browser ขึ้นหน้า Sign in | รัน `docker compose exec purrclaws purrbot pair` จะได้ลิงก์ที่ใช้ได้ เอาไปเปิดใน browser นั้น |
| build จบด้วย `signal: 9, SIGKILL` หรือ `cannot allocate memory` | RAM ไม่พอ ให้ Docker ใช้ RAM เพิ่ม หรือ compile ทีละอย่างด้วย `docker compose build --build-arg JOBS=1` แล้วรันคำสั่งที่สามอีกครั้ง |
| อย่างอื่น | `docker compose logs` |

ค่าที่ปรับได้อยู่ใน [`.env.example`](.env.example) ครบทุกตัว อยากเปลี่ยนบรรทัดไหนก็ก๊อปไปใส่ไฟล์ `.env` แล้วรัน `docker compose up -d`

ถ้าจะลง purrclaws ตัวที่สองในเครื่องเดียวกัน ต้องตั้งชื่อและ port ของมันใน `.env` **ก่อน** `up` ครั้งแรก:
`COMPOSE_PROJECT_NAME=purrclaws-two` กับ `PURRCLAWS_PORT=4750` ถ้าไม่ตั้งชื่อ `up` ของตัวที่สองจะยึด container
และแชตของตัวแรกไป และ `down --volumes` ของมันจะลบของตัวแรกด้วย

## เริ่มใช้

1. เปิดมาจะเจอทีมแมวห้าตัว กดที่ **Siam** แล้วกด **แชตใหม่** พิมพ์งานที่อยากให้ทำลงไป ไทยหรืออังกฤษก็ได้
2. ก่อน agent จะแก้ไฟล์หรือรันคำสั่ง จะมีการ์ดขึ้นมาถาม ให้คุณกด **อนุญาต** หรือ **ปฏิเสธ** (จะอนุญาตเครื่องมือนั้นไปตลอดแชตก็ได้) ถ้าไม่ได้เปิดแชตนั้นอยู่
   กระดิ่งด้านบนจะบอกว่ามีเรื่องรอ จะให้ถามบ่อยแค่ไหน เลือกได้ที่ปุ่ม **ถามก่อน** ใต้แชต
3. **แชตใหม่** เริ่มในโฟลเดอร์ไหนก็ได้ แยกโฟลเดอร์ให้แต่ละงานจะดีที่สุด ([เอาโฟลเดอร์ในเครื่องเข้ามาใช้](#ไฟล์ของคุณ))
4. ไปที่ **Workspaces → ห้อง** กด **ใหม่** เพื่อสร้างห้อง จะใส่แมวตัวเดียวหรือหลายตัวก็ได้ อยากถามตัวเดียวก็พิมพ์ `@Korat` ถ้าไม่เรียกชื่อ ทุกตัวจะผลัดกันตอบ
5. หน้า **Workspaces → งาน** ใช้มอบงานให้สมาชิกทีละตัว เสร็จแล้วผลจะขึ้นตรงนั้น
6. ปุ่ม **แชต | Terminal** ด้านบน เปิดแชตเดิมในโปรแกรมของ engine นั้นจริงๆ แล้วกลับมาคุยต่อในแชตได้

![การ์ดถามก่อนเขียนไฟล์ มีปุ่มอนุญาตและปฏิเสธ (ภาพจากหน้าภาษาอังกฤษ)](docs/proof/13-docs/allow.png)

หน้าเว็บมีภาษาไทย และเปลี่ยนหน้าตาได้สี่แบบ อยู่ใน ตั้งค่า → browser นี้

## ใช้จากมือถือ

purrclaws เปิดรับเฉพาะในเครื่องตัวเอง เครื่องอื่นต้องเข้าผ่าน [Tailscale](https://tailscale.com) เครือข่ายส่วนตัวของเครื่องคุณเอง
พอลงไว้ทั้งคอมทั้งมือถือแล้ว ไปที่ **ตั้งค่า → จับคู่มือถือ** จะมีคำสั่งให้รันบนคอมหนึ่งบรรทัด เอาที่อยู่ที่คำสั่งนั้นพิมพ์ออกมาไปใส่ในช่องบนหน้าเดียวกัน แล้วใช้มือถือสแกน QR ที่ขึ้นมา
สแกนครั้งเดียวแล้วเข้าได้ยาว จะกด "Add to Home Screen" ให้เป็นแอปก็ได้ มีแอป native สำหรับ iPhone กับ iPad ด้วย
แต่ต้อง build เองด้วย Xcode ตาม [`apps/ios`](apps/ios/README.md)

ถ้าอยากให้บัญชี Tailscale ของคุณเข้าได้เลยโดยไม่ต้องสแกน ใส่สองบรรทัดนี้ใน `.env` แล้วรัน `docker compose up -d`

```bash
PURRBOT_TAILNET_USERS=you@example.com                     # บัญชี Tailscale ของคุณ เข้ามาเป็น admin
PURRBOT_PAIR_BASE=https://<machine>.<tailnet>.ts.net      # ที่อยู่ที่ tailscale serve บอกมา
```

## ให้คนอื่นใช้ด้วย

คนอื่นมีบัญชีของตัวเองได้ ไปที่ **ตั้งค่า → ผู้ใช้** แล้วสร้างลิงก์ส่งให้ (ถ้ายังไม่มีที่อยู่ของ Tailscale ลิงก์จะเปิดได้บนเครื่องนี้เท่านั้น) เขาจะตั้งรหัสผ่านเองจากลิงก์นั้น จะเพิ่ม passkey ทีหลังก็ได้ สิทธิ์มีสองแบบ

- **admin** ทำได้ทุกอย่างเหมือนคุณ
- **user** คุยกับแมวในทีมได้ แต่เห็นเฉพาะแชตของตัวเอง agent ของเขาทำงานในโฟลเดอร์แยกของแต่ละคน ไม่มี shell ต่อเน็ตไม่ได้
  จะเขียนไฟล์ก็ต้องรอ admin กดอนุญาตก่อน (ถ้าจะให้เขียนในโฟลเดอร์ของตัวเองได้เลยโดยไม่ต้องถาม เปลี่ยนได้ที่ ตั้งค่า → ผู้ใช้)

คนอื่นใน tailnet เดียวกันที่เปิดเข้ามา จะค้างที่หน้ารอจนกว่าคุณจะอนุมัติในหน้านั้น ถ้าอยากให้เข้าด้วยบัญชี Google ก็มี
[plugin](plugins/signin-google/README.md) ให้

## ทีมที่มาด้วยกัน

| | หน้าที่ | engine |
|---|---|---|
| **Siam** สยาม | หัวหน้า แบ่งงาน ตามงาน ไม่ให้ใครพูดเกินจริง | thClaws |
| **Supha** ศุภา | ลงมือทำ | omp |
| **Korat** โคราช | ตรวจงาน ลองทำให้พัง | thClaws |
| **Manee** มณี | เขียน ทั้งไทยและอังกฤษ | thClaws |
| **Konja** โกนจา | ดูแลเครื่อง | omp |

ห้าตัวนี้คือแมวไทยโบราณห้าสายพันธุ์ เบื้องหลังเป็นไฟล์ YAML ไม่กี่ไฟล์ใน `~/charter` ซึ่งเป็น git repository ใน container
และเป็นของคุณ จะแก้ในไฟล์แล้วกด **อ่านใหม่** ที่หน้า **Live → ทีม** กด **เพิ่มสมาชิก** ในหน้านั้น หรือเอาทีมของคุณเองมาใส่แทนก็ได้ วิธีอยู่ใน
[`charter/README.md`](charter/README.md) (ภาษาอังกฤษ)

## Engine กับโมเดล

- **thClaws** รันอยู่ใน server เลย เป็นตัวที่ใช้ถ้าไม่ได้เลือก คำสั่ง shell ของมันเขียนได้แค่ในโฟลเดอร์ของแชต
- **omp** รันข้างๆ กัน process เดียวดูแลทุกแชต และจะถามก่อนทุกคำสั่ง ทุกครั้งที่แก้ไฟล์

ทั้งคู่ใช้ GLM ผ่าน key ของ Z.ai ที่คุณใส่ไว้ ถ้าไม่ได้เลือกโมเดลก็จะเป็น `zai/glm-5.4` จะเลือก engine กับโมเดลแยกเป็นโฟลเดอร์
ให้กดในกล่องใต้แชต แยกเป็นตัวให้ไปที่หน้าตั้งค่าของสมาชิก ถ้าจะเปลี่ยนทั้งระบบอยู่ใน ตั้งค่า → Engines ส่วนแชตที่เริ่มไปแล้ว
จะอยู่กับ engine เดิมไปจนจบ

ระหว่างที่ไม่มีข้อความเข้ามา แชตจะหลับ ไม่เสียค่าโมเดล ถ้าอยากให้ตื่นอยู่ตลอด กด **รันใน herdr** แชตจะไปเปิดค้างใน terminal ของ
[herdr](https://herdr.dev) และยังดูจากหน้าเว็บได้เหมือนเดิม ถ้า restart purrclaws หรือเครื่อง terminal นั้นจะปิดไป แชตยังอยู่
กด **รันใน herdr** อีกครั้งก็เปิดใหม่ได้ ส่วนสมาชิกที่ตั้งให้รันยาวจะถูกปลุกขึ้นมาเอง

นอกจากนี้ยังมี plugin [MQTT](plugins/mqtt/README.md), [Cloudflare tunnel](plugins/cloudflare-tunnel/README.md) (ต้องมี `cloudflared` ซึ่ง image ไม่ได้ใส่มาให้)
หรือจะ[เขียนเอง](plugins/README.md) ก็ได้ และมี [HTTP API](docs/api.md) ที่ต่อ MCP ได้ด้วย

## สั่งจาก command line

อะไรที่หน้าเว็บทำได้ สั่งจาก terminal หรือให้ agent ตัวอื่นสั่งก็ได้ คำสั่งทั้งหมดอยู่ใน [`docs/cli.md`](docs/cli.md)

```bash
docker compose exec purrclaws purrclaws doctor            # ตอนนี้ส่งข้อความแล้วจะได้คำตอบไหม
docker compose exec purrclaws purrclaws ask siam "hello"  # คำตอบไหลออกมาเรื่อยๆ
```

## ไฟล์ของคุณ

agent อยู่ใน `/home/purr` ของ container ซึ่งเป็น Docker volume แชตกับทีมจึงไม่หายไปกับ container ส่วนค่าที่ตั้งไว้ รายชื่อคน
และ key อยู่อีก volume หนึ่งที่ agent เปิดไม่ได้
ถ้าอยากให้มันทำงานในโฟลเดอร์ของเครื่องนี้ เขียนชื่อโฟลเดอร์ลงใน `compose.override.yaml` ข้างๆ `compose.yaml` แล้วรัน
`docker compose up -d` มันจะอ่านเขียนที่นั่นด้วย user id 1000

```yaml
services:
  purrclaws:
    volumes:
      - ~/Code/my-project:/home/purr/my-project
```

### อัปเดต

```bash
git pull && docker compose up -d --build --wait
```

image ตัวเก่ายังอยู่ในดิสก์ จะเอาออกก็ `docker image prune`

### สำรองข้อมูล

ทุกอย่างรวมเป็นไฟล์เดียว ในนั้นมีข้อมูลที่ใช้เข้าระบบอยู่ด้วย ไฟล์จึงตั้งให้คุณอ่านได้คนเดียว

```bash
docker compose stop; (umask 077; docker compose run --rm -T purrclaws backup > purrclaws.tgz < /dev/null); docker compose up -d --wait
```

เอากลับคืน จะคืนที่เดิมหรือที่ clone ใหม่บนเครื่องอื่นก็ได้ (เครื่องนั้นต้องมี key แล้ว)

```bash
docker compose stop; docker compose run --rm -T --cap-add FOWNER purrclaws restore < purrclaws.tgz; docker compose up -d --wait
```

### ถอนการติดตั้ง

แชตกับไฟล์ทั้งหมดในนั้นจะหายไปด้วย

```bash
docker compose down --volumes --rmi local
```

## agent เข้าถึงอะไรได้บ้าง

- server กับ agent รันด้วย user ธรรมดา (id 1000) ไม่มี capability ใช้ RAM ได้ไม่เกิน 4 GB เปิดได้ไม่เกิน 2048 process
  และขอสิทธิ์เพิ่มเองไม่ได้ แต่ต่อเน็ตได้ นอกจากโมเดลแล้ว ตัว herdr เมื่อทำงานจะไปถาม herdr.dev หากฎล่าสุดสำหรับแยกว่า agent ตัวไหนเป็นตัวไหน
- shell ของ thClaws เขียนได้เฉพาะโฟลเดอร์ของแชต `/tmp` และ cache ของ package (ใช้ Landlock ของ Linux ถ้า kernel ไม่มี
  log จะบอก) แชตที่ไม่ได้เลือกโฟลเดอร์จะรันใน home จึงเขียนได้ทั้ง home แยกโฟลเดอร์ให้แต่ละงานไว้ดีกว่า
- omp ไม่มีรั้วแบบนั้น มันถามก่อน ยกเว้นคุณเลือก **ข้ามทั้งหมด** พอสั่งรันแล้ว คำสั่งนั้นเขียนที่ไหนใน `/home/purr` ก็ได้
- คำสั่งที่ agent รันไม่ถือว่าเป็นคุณ มันอ่านค่าที่ตั้งไว้ รายชื่อคน หรือลิงก์จับคู่ไม่ได้ สั่ง purrclaws แทนคุณไม่ได้
  และกดอนุญาตการ์ดของตัวเองไม่ได้ แต่ยังคุยกับ agent ตัวอื่นในทีมได้ ซึ่งตัวนั้นทำงานด้วยสิทธิ์ของมันเอง
  รายละเอียดกับช่องที่ยังเหลืออยู่ใน [`docs/security.md`](docs/security.md#inside-the-container) (ภาษาอังกฤษ)
  ถึงอย่างนั้นสิ่งที่กันไว้ได้แน่ๆ คือตัว container เข้าถึงได้แค่สิ่งที่คุณ mount เข้าไป กับเน็ต
- key ไม่ได้อยู่ใน image ค่าของ container หรือ log และคำสั่งที่ agent รันใน container ก็อ่านไม่ได้ มีแค่ server ที่ถือไว้
  แล้วส่งต่อคำขอของ engine ไปที่ Z.ai ให้ ส่วนในหน้าจอของ engine เอง (Terminal กับ herdr) คำสั่งจะเจอแค่ ticket
  ซึ่งใช้ถามโมเดลได้ตราบที่หน้าจอนั้นยังเปิดอยู่ ใช้ทำอย่างอื่นไม่ได้ ถ้ารันแบบไม่มี container ไฟล์ key เป็นไฟล์ของคุณ
  คำสั่งที่คุณอนุญาตอาจอ่านได้

## ข้างในเป็นยังไง

หน้าเว็บเป็น React ส่วน server เป็นโปรแกรม Rust ตัวเดียว thClaws เป็น library อยู่ในนั้นเลย ส่วน omp กับ herdr server
คุยด้วยผ่าน SDK ของ omp และ socket ของ herdr key ของโมเดลมีโปรแกรมนี้ถืออยู่ตัวเดียว ทั้งหน้าเว็บและแนวคิดมาจาก
[purrbot](https://github.com/nat-build-with-oracle/purrbot) เว็บแชตสำหรับ Claude Code ที่เราเปลี่ยน engine แล้วเขียน server ใหม่
server เดิมยังเก็บไว้ใน [`server/`](server) เราบันทึกไว้ว่ามันตอบอะไรบ้าง แล้วถาม server ใหม่ด้วยคำถามชุดเดียวกัน
[เทียบทีละ route](docs/contract/README.md)

ถ้าจะพัฒนาต่อ รูปวาดกับคำสั่งทั้งหมดอยู่ใน [README ภาษาอังกฤษ](README.md#how-it-is-built) กติกาของ repo อยู่ใน
[`AGENTS.md`](AGENTS.md) และรายละเอียดของ server อยู่ใน [`docs/rust.md`](docs/rust.md) จะรันโดยไม่ใช้ container
บน Linux หรือ Mac ก็ได้ [วิธีอยู่ตรงนี้](README.md#without-a-container)
