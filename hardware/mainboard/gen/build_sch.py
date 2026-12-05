import sys
from design import D
import project
import sch
problems, nets = D.check()
for p in problems:
    print("CHECK:", p)
out = sys.argv[1]
sch.build(D, out, "tandem-mainboard")
project.write(out, "tandem-mainboard", nets)
print(len(D.parts), "parts", len(nets), "nets")
