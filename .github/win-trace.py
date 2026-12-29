# Runs on the disposable runner. Keeps only the picker's samples, waits and stacks of an xperf dump.
import sys,re
keep=re.compile(r'^\s*(SampledProfile|Stack|CSwitch|ReadyThread|P-Start|T-Start|I-Start|HardFault|PageFault|DiskRead)\s*,')
threads=set(); out=open(sys.argv[2],'w',encoding='utf-8'); header=True
for line in open(sys.argv[1],encoding='utf-8',errors='replace'):
    if header:
        out.write(line)
        if line.startswith('EndHeader'): header=False
        continue
    m=keep.match(line)
    if not m: continue
    kind=m[1]
    if kind=='Stack':
        f=[x.strip() for x in line.split(',')]
        if f[2] in threads: out.write(','.join(f)+'\n')
    elif 'clept-window.exe' in line:
        f=[x.strip() for x in line.split(',')]
        if kind=='T-Start' and len(f)>3: threads.add(f[3])
        out.write(','.join(f)+'\n')
