#!/usr/bin/env python3
"""Reproduce the bundled CPU LighterGlue model. Python is only needed for export.

Pinned environment: torch==2.2.2 kornia==0.7.3 onnx==1.17.0 numpy==1.26.4.
Usage: python scripts/prepare-lighterglue.py --weights /path/to/xfeat-lighterglue.pt
The checkpoint is downloaded and SHA256-verified when --weights is omitted.
"""
import argparse
import hashlib
import subprocess
import tempfile
from pathlib import Path
import torch
import onnx
import kornia
from torch import nn
from torch.nn import functional as F
from kornia.feature.lightglue import LightGlue

COMMIT = "e92685f57f8318b18725c5c8c0bd28c7fe188d9a"
CHECKSUM = "766102df37f11189efe5b0811d1f47c72b22629b79bfabfcfff9d2a2f84654b8"
CONFIG = dict(name="xfeat",input_dim=64,descriptor_dim=96,add_scale_ori=False,
              add_laf=False,scale_coef=1.0,n_layers=6,num_heads=1,flash=True,
              mp=False,depth_confidence=-1,width_confidence=-1,filter_threshold=0.1,weights=None)

class Core(nn.Module):
    def __init__(self,model):
        super().__init__(); self.model=model
    def encoding(self,k):
        p=self.model.posenc.Wr(k)
        return p.cos().repeat_interleave(2,-1),p.sin().repeat_interleave(2,-1)
    def self_block(self,block,x,enc):
        qkv=block.Wqkv(x).reshape(1,-1,96,3)
        q,k,v=qkv[:,:,:,0],qkv[:,:,:,1],qkv[:,:,:,2]
        def rotate(t):
            t=t.reshape(1,-1,48,2)
            # Explicit axis: Torch 2.2 ONNX mis-infers negative stack axes after sliced reshapes.
            return torch.stack((-t[:,:,:,1],t[:,:,:,0]),3).reshape(1,-1,96)
        q=q*enc[0]+rotate(q)*enc[1]
        k=k*enc[0]+rotate(k)*enc[1]
        message=block.out_proj(((q @ k.transpose(1,2))*(96**-.5)).softmax(-1) @ v)
        return x+block.ffn(torch.cat((x,message),-1))
    def cross_block(self,b,x,y):
        q,k=b.to_qk(x)*(96**-.25),b.to_qk(y)*(96**-.25)
        sim=q @ k.transpose(1,2)
        m0=b.to_out(sim.softmax(-1) @ b.to_v(y))
        m1=b.to_out(sim.transpose(1,2).softmax(-1) @ b.to_v(x))
        return x+b.ffn(torch.cat((x,m0),-1)),y+b.ffn(torch.cat((y,m1),-1))
    def forward(self,k0,k1,d0,d1):
        m=self.model
        d0,d1=m.input_proj(d0),m.input_proj(d1)
        e0,e1=self.encoding(k0),self.encoding(k1)
        for layer in m.transformers:
            d0=self.self_block(layer.self_attn,d0,e0)
            d1=self.self_block(layer.self_attn,d1,e1)
            d0,d1=self.cross_block(layer.cross_attn,d0,d1)
        a=m.log_assignment[-1]
        p0,p1=a.final_proj(d0)/(96**.25),a.final_proj(d1)/(96**.25)
        sim=p0 @ p1.transpose(1,2)
        z0,z1=a.matchability(d0),a.matchability(d1)
        return F.log_softmax(sim,dim=2)+F.log_softmax(sim,dim=1)+F.logsigmoid(z0)+F.logsigmoid(z1).transpose(1,2)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--weights",type=Path)
    parser.add_argument("--output",type=Path,default=Path(__file__).resolve().parents[1]/"src-tauri/resources/lighterglue/model.onnx")
    args=parser.parse_args()
    assert torch.__version__.split("+")[0]=="2.2.2" and kornia.__version__=="0.7.3" and onnx.__version__=="1.17.0", "Use the pinned export environment"
    torch.set_num_threads(1)
    with tempfile.TemporaryDirectory() as temp:
        checkpoint=args.weights or Path(temp)/"xfeat-lighterglue.pt"
        if not args.weights:
            subprocess.run(["curl","-fLsS","--max-time","120","-o",str(checkpoint),f"https://raw.githubusercontent.com/verlab/accelerated_features/{COMMIT}/weights/xfeat-lighterglue.pt"],check=True)
        assert hashlib.sha256(checkpoint.read_bytes()).hexdigest()==CHECKSUM,"Checkpoint checksum mismatch"
        model=LightGlue(None,**CONFIG).eval().cpu()
        state=torch.load(checkpoint,map_location="cpu",weights_only=True)
        state={k:v for k,v in state.items() if not k.startswith("extractor.")}
        for i in range(6):
            for old,new in [(f"self_attn.{i}",f"transformers.{i}.self_attn"),(f"cross_attn.{i}",f"transformers.{i}.cross_attn"),("matcher.","")]:
                state={k.replace(old,new):v for k,v in state.items()}
        assert set(dict(model.named_parameters())).issubset(state),"Missing learned weights"
        state["confidence_thresholds"]=model.state_dict()["confidence_thresholds"]
        model.load_state_dict(state,strict=True)
        core=Core(model).eval()
        gen=torch.Generator().manual_seed(20261209)
        inputs=(torch.rand(1,192,2,generator=gen)*2-1,torch.rand(1,128,2,generator=gen)*2-1,F.normalize(torch.rand(1,192,64,generator=gen),dim=-1),F.normalize(torch.rand(1,128,64,generator=gen),dim=-1))
        with torch.inference_mode():
            torch.onnx.export(core,inputs,args.output,opset_version=17,input_names=["keypoints0","keypoints1","descriptors0","descriptors1"],output_names=["scores"],dynamic_axes={"keypoints0":{1:"N"},"descriptors0":{1:"N"},"keypoints1":{1:"M"},"descriptors1":{1:"M"},"scores":{1:"N",2:"M"}})
        onnx.checker.check_model(str(args.output),full_check=True)
        print(hashlib.sha256(args.output.read_bytes()).hexdigest(),args.output)

if __name__=="__main__":main()
