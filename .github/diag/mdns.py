import socket,struct,subprocess,time,urllib.request
EXE=r'C:\Program Files\Umbral iPhone\umbral-iphone.exe'; G='224.0.0.251'
ips=[l.strip() for l in subprocess.run(['powershell','-NoProfile','-c',"(Get-NetIPAddress -AddressFamily IPv4 | ? IPAddress -ne '127.0.0.1').IPAddress"],capture_output=True,text=True).stdout.split() if l.strip()]
print('interfaces',ips); s={}
for ip in ips:
    k=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); k.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); k.bind((ip,5353)); k.setsockopt(socket.IPPROTO_IP,socket.IP_ADD_MEMBERSHIP,socket.inet_aton(G)+socket.inet_aton(ip)); k.setsockopt(socket.IPPROTO_IP,socket.IP_MULTICAST_IF,socket.inet_aton(ip)); k.settimeout(.001); s[ip]=k
def poll(sec,label,t0,limit=12):
    end=time.time()+sec; n=0
    while time.time()<end:
        for ip,k in s.items():
            try: d,a=k.recvfrom(9000)
            except OSError: continue
            if d[2]&0x80 and b'umbral-iphone-' in d.lower():
                n+=1
                if n<=limit: print(f'  {label} +{(time.time()-t0)*1000:7.1f} ms por {ip:15} desde {a[0]:15} anuncia A={socket.inet_ntoa(d[-4:])} ttl={struct.unpack(">I",d[-10:-6])[0]} {len(d)} bytes')
    print('  ',label,'total',n)
t0=time.time(); p=subprocess.Popen([EXE]); poll(3,'arranque',t0)
q=lambda qu: bytes(4)+b'\0\1'+bytes(6)+b'\x08_airplay\x04_tcp\x05local\0'+struct.pack('>HH',12,0x8001 if qu else 1)
for qu in (0,1):
    for ip,k in s.items():
        t0=time.time(); k.sendto(q(qu),(G,5353)); poll(.4,('QU' if qu else 'QM')+f' por {ip}',t0)
urllib.request.urlopen('http://127.0.0.1:7200/api/cmd?close=1',timeout=5).read(); poll(1,'cierre',time.time()); p.wait(10)
