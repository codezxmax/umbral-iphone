import socket,struct,subprocess,sys,time,threading,urllib.request
EXE=sys.argv[1]; G='224.0.0.251'
ips=subprocess.run(['powershell','-NoProfile','-c',"(Get-NetIPAddress -AddressFamily IPv4 | ? IPAddress -ne '127.0.0.1').IPAddress"],capture_output=True,text=True).stdout.split()
got=[]; 
def rx(ip,k):
    while True:
        try: d,a=k.recvfrom(9000)
        except OSError: return
        if d[2]&0x80 and b'umbral-iphone-' in d.lower(): got.append((time.perf_counter(),ip,a[0],socket.inet_ntoa(d[-4:]),struct.unpack('>I',d[-10:-6])[0]))
s={}
for ip in ips:
    k=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); k.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); k.bind((ip,5353)); k.setsockopt(socket.IPPROTO_IP,socket.IP_ADD_MEMBERSHIP,socket.inet_aton(G)+socket.inet_aton(ip)); k.setsockopt(socket.IPPROTO_IP,socket.IP_MULTICAST_IF,socket.inet_aton(ip)); s[ip]=k; threading.Thread(target=rx,args=(ip,k),daemon=True).start()
for run in range(3):
    got.clear(); t0=time.perf_counter(); p=subprocess.Popen([EXE]); up=None
    while up is None and time.perf_counter()-t0<15:
        try: socket.create_connection(('127.0.0.1',7000),.2).close(); up=time.perf_counter()-t0
        except OSError: pass
    time.sleep(2.2); print(f'vuelta {run}: puerto 7000 a los {up*1000:.0f} ms | anuncios (ms):',[(round((t-t0)*1000),a) for t,ip,src,a,ttl in got][:10],'| IP equivocada:',[g for g in got if g[1]!=g[3]])
    if run==2:
        for qu in (0,1):
            u=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); ip=ips[-1]; got.clear(); t=time.perf_counter(); s[ip].sendto(bytes(4)+b'\0\1'+bytes(6)+b'\x08_airplay\x04_tcp\x05local\0'+struct.pack('>HH',12,0x8001 if qu else 1),(G,5353)); time.sleep(.3)
            print('pregunta','QU' if qu else 'QM','por',ip,'-> respuestas a los (ms)',[round((g[0]-t)*1000,1) for g in got])
    urllib.request.urlopen('http://127.0.0.1:7200/api/cmd?close=1',timeout=5).read(); p.wait(10)
